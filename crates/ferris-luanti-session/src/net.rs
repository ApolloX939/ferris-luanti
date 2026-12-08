//! Tokio UDP driver for a [`Connection`].
//!
//! [`UdpTransport`] owns a connected [`UdpSocket`] and a sans-I/O
//! [`Connection`], and does the only impure work: reading datagrams, writing
//! datagrams, and sleeping until the connection's next timer.
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use ferris_luanti_session::net::UdpTransport;
//!
//! let mut t = UdpTransport::connect("127.0.0.1:30000").await?;
//! t.send(0, b"payload", true).await?;
//! while let Some(incoming) = t.next().await? {
//!     println!("{} bytes on channel {}", incoming.data.len(), incoming.channel);
//! }
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::future::pending;
use std::io;
use std::time::Duration;

use tokio::net::{ToSocketAddrs, UdpSocket, lookup_host};
use tokio::time::{Instant, sleep_until};

use crate::transport::connection::{ConnError, Connection, Incoming};

/// Size of the receive buffer, matching Luanti's `packet_maxsize` of 1500
/// (verified against 5.18.0 `mtp/threads.cpp`).
pub const RECV_BUFFER_SIZE: usize = 1500;

/// Errors from [`UdpTransport`].
#[derive(Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum TransportError {
    /// The socket failed.
    Io(#[cfg_attr(feature = "serde", serde(serialize_with = "as_message"))] io::Error),
    /// The connection rejected the operation.
    Conn(ConnError),
}

/// An error of the system's, which in JSON is only what it says.
#[cfg(feature = "serde")]
fn as_message<S: serde::Serializer>(error: &io::Error, to: S) -> Result<S::Ok, S::Error> {
    to.collect_str(error)
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "socket error: {e}"),
            Self::Conn(e) => write!(f, "connection error: {e}"),
        }
    }
}

impl std::error::Error for TransportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Conn(e) => Some(e),
        }
    }
}

impl From<io::Error> for TransportError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ConnError> for TransportError {
    fn from(e: ConnError) -> Self {
        Self::Conn(e)
    }
}

/// A [`Connection`] driven over a connected tokio [`UdpSocket`].
///
/// [`next`](Self::next) is cancel-safe, so it can be used inside
/// `tokio::select!` alongside other event sources, with calls to
/// [`send`](Self::send) in between. Sends are not tied to `next`: a send
/// that is dropped half-way leaves its data queued for the next call.
#[derive(Debug)]
pub struct UdpTransport {
    socket: UdpSocket,
    conn: Connection,
    start: Instant,
    buf: Box<[u8]>,
    /// A datagram the socket was not ready to accept yet.
    pending: Option<Vec<u8>>,
}

impl UdpTransport {
    /// Resolves `server`, opens a socket connected to it, and starts the
    /// handshake by queueing Luanti's initial packet.
    pub async fn connect(server: impl ToSocketAddrs) -> Result<Self, TransportError> {
        let addr = lookup_host(server)
            .await?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no addresses found"))?;
        let bind = if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = UdpSocket::bind(bind).await?;
        socket.connect(addr).await?;
        let mut transport = Self::from_socket(socket);
        transport.handshake().await?;
        Ok(transport)
    }

    /// Wraps an already-connected socket. No handshake is sent; call
    /// [`handshake`](Self::handshake) for that.
    pub fn from_socket(socket: UdpSocket) -> Self {
        let start = Instant::now();
        Self {
            socket,
            conn: Connection::new(Duration::ZERO),
            start,
            buf: vec![0; RECV_BUFFER_SIZE].into_boxed_slice(),
            pending: None,
        }
    }

    /// The server's address.
    pub fn peer_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.socket.peer_addr()
    }

    /// The underlying connection state.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    /// Sends Luanti's initial handshake packet.
    pub async fn handshake(&mut self) -> Result<(), TransportError> {
        let now = self.now();
        self.conn.connect(now)?;
        self.flush().await?;
        Ok(())
    }

    /// Sends `payload` on `channel`. See [`Connection::send`].
    pub async fn send(
        &mut self,
        channel: u8,
        payload: &[u8],
        reliable: bool,
    ) -> Result<(), TransportError> {
        let now = self.now();
        self.conn.send(channel, payload, reliable, now)?;
        self.flush().await?;
        Ok(())
    }

    /// Sends a disconnect and closes the connection.
    pub async fn disconnect(&mut self) -> Result<(), TransportError> {
        self.conn.disconnect();
        self.flush().await?;
        Ok(())
    }

    /// Writes queued datagrams, waiting for the socket to be writable if
    /// needed. [`send`](Self::send) and friends already do this; it is public
    /// for completeness.
    ///
    /// Cancel-safe: an unsent datagram is kept for the next attempt.
    pub async fn flush(&mut self) -> io::Result<()> {
        loop {
            self.try_flush()?;
            if self.pending.is_none() {
                return Ok(());
            }
            self.socket.writable().await?;
        }
    }

    /// Writes queued datagrams without waiting. A datagram the socket cannot
    /// take yet is kept and retried by [`next`](Self::next).
    fn try_flush(&mut self) -> io::Result<()> {
        loop {
            let Some(datagram) = self.pending.take().or_else(|| self.conn.poll_transmit()) else {
                return Ok(());
            };
            match self.socket.try_send(&datagram) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.pending = Some(datagram);
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Drives the connection until a payload arrives.
    ///
    /// Returns `Ok(None)` once the connection has closed (remote disconnect,
    /// local disconnect, or timeout) and everything delivered before then has
    /// been returned; check [`connection`](Self::connection) for the reason.
    /// Datagrams that fail to decode are ignored, as UDP can deliver junk.
    ///
    /// Cancel-safe: dropping the future loses nothing.
    pub async fn next(&mut self) -> Result<Option<Incoming>, TransportError> {
        loop {
            self.try_flush()?;
            if let Some(incoming) = self.conn.recv() {
                return Ok(Some(incoming));
            }
            let Some(deadline) = self.conn.next_timeout() else {
                return Ok(None);
            };
            let wake = self.start + deadline;
            let blocked = self.pending.is_some();
            tokio::select! {
                received = self.socket.recv(&mut self.buf) => {
                    let n = received?;
                    let now = self.now();
                    // Junk or late datagrams are not fatal; real state
                    // changes are visible through `self.conn`.
                    let _ = self.conn.handle_datagram(&self.buf[..n], now);
                }
                () = sleep_until(wake) => {
                    let now = self.now();
                    self.conn.handle_timeout(now);
                }
                _ = async {
                    if blocked {
                        self.socket.writable().await
                    } else {
                        pending::<io::Result<()>>().await
                    }
                } => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::connection::{CloseReason, DEFAULT_TIMEOUT, State};
    use tokio::time::timeout;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Two transports joined over loopback. Neither has sent a handshake.
    async fn loopback_pair() -> (UdpTransport, UdpTransport) {
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        a.connect(b.local_addr().unwrap()).await.unwrap();
        b.connect(a.local_addr().unwrap()).await.unwrap();
        (UdpTransport::from_socket(a), UdpTransport::from_socket(b))
    }

    /// Echoes every non-empty payload back reliably until the link closes.
    async fn echo_server(mut t: UdpTransport) {
        while let Ok(Some(i)) = t.next().await {
            if !i.data.is_empty() {
                t.send(i.channel, &i.data, true).await.unwrap();
            }
        }
    }

    async fn next_non_empty(t: &mut UdpTransport) -> Incoming {
        loop {
            let i = t.next().await.unwrap().expect("connection closed");
            if !i.data.is_empty() {
                return i;
            }
        }
    }

    #[tokio::test]
    async fn echo_over_loopback() {
        let (mut client, server) = loopback_pair().await;
        tokio::spawn(echo_server(server));
        client.handshake().await.unwrap();
        client.send(1, b"hello", true).await.unwrap();
        let got = timeout(LIMIT, next_non_empty(&mut client)).await.unwrap();
        assert_eq!(
            got,
            Incoming {
                channel: 1,
                data: b"hello".to_vec()
            }
        );
    }

    #[tokio::test]
    async fn large_payload_survives_split_and_window() {
        let (mut client, server) = loopback_pair().await;
        tokio::spawn(echo_server(server));
        client.handshake().await.unwrap();
        let payload: Vec<u8> = (0..=255).cycle().take(60_000).collect();
        client.send(2, &payload, true).await.unwrap();
        let got = timeout(LIMIT, next_non_empty(&mut client)).await.unwrap();
        assert_eq!(got.channel, 2);
        assert_eq!(got.data, payload);
    }

    #[tokio::test]
    async fn disconnect_reaches_the_other_side() {
        let (mut client, mut server) = loopback_pair().await;
        client.handshake().await.unwrap();
        client.disconnect().await.unwrap();
        assert_eq!(
            client.connection().state(),
            State::Closed(CloseReason::Local)
        );
        // the handshake payload arrives first, then the link closes
        let end = timeout(LIMIT, async {
            while server.next().await.unwrap().is_some() {}
        })
        .await;
        assert!(end.is_ok());
        assert_eq!(
            server.connection().state(),
            State::Closed(CloseReason::Remote)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silent_peer_times_out() {
        // bound but never answers
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut client = UdpTransport::connect(silent.local_addr().unwrap())
            .await
            .unwrap();
        let start = Instant::now();
        assert!(client.next().await.unwrap().is_none());
        assert_eq!(
            client.connection().state(),
            State::Closed(CloseReason::TimedOut)
        );
        // virtual time: the unacked handshake packet times out at 30s
        assert!(start.elapsed() >= DEFAULT_TIMEOUT);
        drop(silent);
    }

    #[tokio::test]
    async fn junk_datagrams_are_ignored() {
        // a raw "server" that answers the handshake with garbage
        let raw = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut client = UdpTransport::connect(raw.local_addr().unwrap())
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        let (_, client_addr) = timeout(LIMIT, raw.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        raw.send_to(&[], client_addr).await.unwrap();
        raw.send_to(&[1, 2, 3], client_addr).await.unwrap();
        raw.send_to(&[0xAB; 40], client_addr).await.unwrap();

        // nothing to deliver, and the garbage must not close or crash it
        let waited = timeout(Duration::from_millis(200), client.next()).await;
        assert!(waited.is_err(), "next() returned: {waited:?}");
        assert_eq!(client.connection().state(), State::Open);
    }

    #[tokio::test]
    async fn connect_resolves_and_sends_handshake() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let _client = UdpTransport::connect(server.local_addr().unwrap())
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        let n = timeout(LIMIT, server.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        // Luanti's initial packet: RELIABLE(65500) { ORIGINAL }, from peer 0
        assert_eq!(
            &buf[..n],
            [0x4f, 0x45, 0x74, 0x03, 0, 0, 0, 0x03, 0xff, 0xdc, 0x01]
        );
    }
}
