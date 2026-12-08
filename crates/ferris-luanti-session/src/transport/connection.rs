//! A sans-I/O transport connection to one peer.
//!
//! [`Connection`] ties together packet framing, per-channel reliability and
//! split reassembly. The caller owns the socket and the clock:
//!
//! 1. feed received datagrams to [`Connection::handle_datagram`],
//! 2. call [`Connection::handle_timeout`] when [`Connection::next_timeout`]
//!    is reached,
//! 3. send everything from [`Connection::poll_transmit`],
//! 4. read delivered payloads from [`Connection::recv`].
//!
//! Time is a [`Duration`] offset from any fixed monotonic start.
//!
//! Constants marked "verified" were checked against Luanti 5.18.0
//! (`src/network/mtp/internal.h`, `connection.cpp`).

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use ferris_luanti_proto::transport::packet::{Body, Control, DecodeError, HEADER_LEN, Packet};

use super::reliable::{ReliableReceiver, ReliableSender};
use super::split::{Reassembler, SplitError, Splitter};

/// Number of channels (`CHANNEL_COUNT`, verified).
pub const CHANNEL_COUNT: usize = 3;

/// Maximum size of a datagram we send (`MAX_PACKET_SIZE` in Luanti's
/// `connection.cpp`, verified).
pub const MAX_PACKET_SIZE: usize = 512;

/// Bytes a reliable wrapper adds (`RELIABLE_HEADER_SIZE`, verified).
pub const RELIABLE_HEADER_SIZE: usize = 3;

/// Bytes an original packet's type byte adds (`ORIGINAL_HEADER_SIZE`,
/// verified).
pub const ORIGINAL_HEADER_SIZE: usize = 1;

/// Bytes a split chunk header adds: type, seqnum, chunk count, chunk number
/// (verified).
pub const SPLIT_HEADER_SIZE: usize = 7;

/// Keepalive ping interval (`PING_INTERVAL`, verified).
pub const PING_INTERVAL: Duration = Duration::from_secs(5);

/// Time without receiving anything, or without an ack for a reliable packet,
/// before the connection is closed (`CONNECTION_TIMEOUT` in `constants.h`,
/// verified).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Default cap on bodies queued per channel while the send window is full.
pub const DEFAULT_MAX_QUEUED: usize = 4096;

/// Peer id used before the server has assigned one (`PEER_ID_INEXISTENT`,
/// verified).
pub const PEER_ID_UNASSIGNED: u16 = 0;

/// The server's peer id (`PEER_ID_SERVER`, verified).
pub const PEER_ID_SERVER: u16 = 1;

/// Why a connection is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CloseReason {
    /// The remote end sent a disconnect.
    Remote,
    /// [`Connection::disconnect`] was called.
    Local,
    /// Nothing was received for the timeout period.
    TimedOut,
}

/// Connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Packets are flowing.
    Open,
    /// The connection is finished; no more data will be accepted.
    Closed(CloseReason),
}

/// Errors from [`Connection`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ConnError {
    /// The datagram could not be decoded.
    Decode(DecodeError),
    /// A split packet was malformed or exceeded limits.
    Split(SplitError),
    /// The channel number is not below [`CHANNEL_COUNT`].
    BadChannel(u8),
    /// The connection is closed.
    Closed,
    /// Too many bodies are queued waiting for the send window.
    SendQueueFull,
}

impl fmt::Display for ConnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(e) => write!(f, "decode error: {e}"),
            Self::Split(e) => write!(f, "split error: {e}"),
            Self::BadChannel(c) => write!(f, "bad channel {c}"),
            Self::Closed => write!(f, "connection closed"),
            Self::SendQueueFull => write!(f, "send queue full"),
        }
    }
}

impl std::error::Error for ConnError {}

impl From<DecodeError> for ConnError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<SplitError> for ConnError {
    fn from(e: SplitError) -> Self {
        Self::Split(e)
    }
}

/// A payload delivered by the transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// Channel it arrived on.
    pub channel: u8,
    /// The reassembled payload (a game command, not yet parsed).
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
struct Channel {
    sender: ReliableSender,
    receiver: ReliableReceiver,
    splitter: Splitter,
    reassembler: Reassembler,
    /// Bodies waiting for room in the reliable send window.
    queued: VecDeque<Body>,
}

/// Connection tunables.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Largest datagram to send, in bytes.
    pub max_packet_size: usize,
    /// Close after this long without receiving anything.
    pub timeout: Duration,
    /// Send a keepalive ping this often.
    pub ping_interval: Duration,
    /// Cap on bodies queued per channel while the send window is full.
    pub max_queued: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_packet_size: MAX_PACKET_SIZE,
            timeout: DEFAULT_TIMEOUT,
            ping_interval: PING_INTERVAL,
            max_queued: DEFAULT_MAX_QUEUED,
        }
    }
}

/// Transport state for one peer.
#[derive(Debug)]
pub struct Connection {
    config: Config,
    peer_id: u16,
    state: State,
    channels: [Channel; CHANNEL_COUNT],
    outbox: VecDeque<(u8, Body)>,
    inbox: VecDeque<Incoming>,
    last_recv: Duration,
    last_ping: Duration,
}

impl Connection {
    /// Creates an open connection at time `now` with default configuration.
    pub fn new(now: Duration) -> Self {
        Self::with_config(Config::default(), now)
    }

    /// Creates an open connection at time `now`.
    pub fn with_config(config: Config, now: Duration) -> Self {
        Self {
            config,
            peer_id: PEER_ID_UNASSIGNED,
            state: State::Open,
            channels: Default::default(),
            outbox: VecDeque::new(),
            inbox: VecDeque::new(),
            last_recv: now,
            last_ping: now,
        }
    }

    /// Our peer id, as assigned by the server ([`PEER_ID_UNASSIGNED`] until then).
    pub fn peer_id(&self) -> u16 {
        self.peer_id
    }

    /// Current state.
    pub fn state(&self) -> State {
        self.state
    }

    /// Number of reliable packets on `channel` awaiting acknowledgement.
    pub fn unacked(&self, channel: u8) -> usize {
        self.channels
            .get(usize::from(channel))
            .map_or(0, |c| c.sender.in_flight())
    }

    fn channel_index(channel: u8) -> Result<usize, ConnError> {
        let i = usize::from(channel);
        if i < CHANNEL_COUNT {
            Ok(i)
        } else {
            Err(ConnError::BadChannel(channel))
        }
    }

    fn queue(&mut self, channel: usize, body: Body) {
        // `channel` is always < CHANNEL_COUNT, so the cast is lossless.
        self.outbox.push_back((channel as u8, body));
    }

    /// Starts the handshake the way Luanti's client does: an empty reliable
    /// packet on channel 0, sent with an unassigned peer id. The server
    /// answers by assigning a peer id.
    pub fn connect(&mut self, now: Duration) -> Result<(), ConnError> {
        self.send(0, &[], true, now)
    }

    /// Sends `payload` on `channel`, splitting it if it does not fit in one
    /// datagram. Reliable sends are retransmitted until acknowledged.
    pub fn send(
        &mut self,
        channel: u8,
        payload: &[u8],
        reliable: bool,
        now: Duration,
    ) -> Result<(), ConnError> {
        if self.state != State::Open {
            return Err(ConnError::Closed);
        }
        let ch = Self::channel_index(channel)?;
        let overhead = HEADER_LEN + if reliable { RELIABLE_HEADER_SIZE } else { 0 };
        let avail = self.config.max_packet_size.saturating_sub(overhead);

        let bodies = if payload.len() + ORIGINAL_HEADER_SIZE <= avail {
            vec![Body::Original(payload.to_vec())]
        } else {
            let chunk = avail.saturating_sub(SPLIT_HEADER_SIZE);
            self.channels[ch].splitter.split(payload, chunk)?
        };

        if reliable {
            if self.channels[ch].queued.len() + bodies.len() > self.config.max_queued {
                return Err(ConnError::SendQueueFull);
            }
            self.channels[ch].queued.extend(bodies);
            self.flush_queued(ch, now);
        } else {
            for b in bodies {
                self.queue(ch, b);
            }
        }
        Ok(())
    }

    /// Moves queued reliable bodies into the send window while it has room.
    fn flush_queued(&mut self, ch: usize, now: Duration) {
        while self.channels[ch].sender.can_send() {
            let Some(body) = self.channels[ch].queued.pop_front() else {
                break;
            };
            match self.channels[ch].sender.send(body, now) {
                Ok(wire) => self.queue(ch, wire),
                Err(_) => break,
            }
        }
    }

    /// Processes a received datagram.
    ///
    /// Malformed datagrams return an error and otherwise have no effect.
    pub fn handle_datagram(&mut self, bytes: &[u8], now: Duration) -> Result<(), ConnError> {
        if self.state != State::Open {
            return Err(ConnError::Closed);
        }
        let packet = Packet::decode(bytes)?;
        let ch = Self::channel_index(packet.channel)?;
        self.last_recv = now;
        self.handle_body(ch, packet.body, now)
    }

    fn handle_body(&mut self, ch: usize, body: Body, now: Duration) -> Result<(), ConnError> {
        match body {
            Body::Control(Control::Ack(seqnum)) => {
                self.channels[ch].sender.ack(seqnum, now);
                self.flush_queued(ch, now);
            }
            Body::Control(Control::SetPeerId(id)) => {
                // Luanti only accepts this while no id has been assigned yet.
                if self.peer_id == PEER_ID_UNASSIGNED {
                    self.peer_id = id;
                }
            }
            Body::Control(Control::Ping) => {}
            Body::Control(Control::Disconnect) => {
                self.state = State::Closed(CloseReason::Remote);
            }
            Body::Original(data) => self.inbox.push_back(Incoming {
                channel: ch as u8,
                data,
            }),
            Body::Split {
                seqnum,
                chunk_count,
                chunk_num,
                data,
            } => {
                if let Some(data) =
                    self.channels[ch]
                        .reassembler
                        .push(seqnum, chunk_count, chunk_num, data)?
                {
                    self.inbox.push_back(Incoming {
                        channel: ch as u8,
                        data,
                    });
                }
            }
            Body::Reliable { seqnum, inner } => {
                let got = self.channels[ch].receiver.receive(seqnum, *inner);
                if let Some(ack) = got.ack {
                    self.queue(ch, Body::Control(Control::Ack(ack)));
                }
                for body in got.delivered {
                    self.handle_body(ch, body, now)?;
                }
            }
        }
        Ok(())
    }

    /// Runs time-based work: retransmissions, keepalive pings, and timeout.
    pub fn handle_timeout(&mut self, now: Duration) {
        if self.state != State::Open {
            return;
        }
        if now.saturating_sub(self.last_recv) >= self.config.timeout {
            self.state = State::Closed(CloseReason::TimedOut);
            return;
        }
        // Like Luanti, also give up if a reliable packet has gone unacked for
        // the whole timeout, even if other traffic keeps arriving.
        let stalled = self.channels.iter().any(|c| {
            c.sender
                .oldest_unacked_age(now)
                .is_some_and(|age| age >= self.config.timeout)
        });
        if stalled {
            self.state = State::Closed(CloseReason::TimedOut);
            return;
        }
        for ch in 0..CHANNEL_COUNT {
            for body in self.channels[ch].sender.poll_retransmit(now) {
                self.queue(ch, body);
            }
            self.flush_queued(ch, now);
        }
        if now.saturating_sub(self.last_ping) >= self.config.ping_interval {
            // Luanti sends pings reliably on channel 0 and restarts the timer
            // whether or not the window had room. The ack provides an RTT
            // sample and proves the link is alive.
            self.last_ping = now;
            self.channels[0]
                .queued
                .push_back(Body::Control(Control::Ping));
            self.flush_queued(0, now);
        }
    }

    /// The next time [`handle_timeout`](Self::handle_timeout) should be
    /// called, or `None` if the connection is closed.
    pub fn next_timeout(&self) -> Option<Duration> {
        if self.state != State::Open {
            return None;
        }
        let timers = [
            Some(self.last_recv + self.config.timeout),
            Some(self.last_ping + self.config.ping_interval),
        ];
        timers
            .into_iter()
            .chain(self.channels.iter().map(|c| c.sender.next_timeout()))
            .flatten()
            .min()
    }

    /// Takes the next datagram to send, if any.
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        let (channel, body) = self.outbox.pop_front()?;
        Some(
            Packet {
                peer_id: self.peer_id,
                channel,
                body,
            }
            .encode(),
        )
    }

    /// Takes the next delivered payload, if any.
    pub fn recv(&mut self) -> Option<Incoming> {
        self.inbox.pop_front()
    }

    /// Queues a disconnect and closes the connection.
    pub fn disconnect(&mut self) {
        if self.state != State::Open {
            return;
        }
        self.queue(0, Body::Control(Control::Disconnect));
        self.state = State::Closed(CloseReason::Local);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::transport::packet::PROTOCOL_ID;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn drain(c: &mut Connection) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| c.poll_transmit()).collect()
    }

    /// Delivers everything `from` has queued to `to`, optionally dropping
    /// datagrams for which `drop` returns true. Returns datagrams delivered.
    fn pump(
        from: &mut Connection,
        to: &mut Connection,
        now: Duration,
        mut drop: impl FnMut(usize) -> bool,
    ) -> usize {
        let mut delivered = 0;
        for (i, d) in drain(from).into_iter().enumerate() {
            if drop(i) {
                continue;
            }
            to.handle_datagram(&d, now).unwrap();
            delivered += 1;
        }
        delivered
    }

    fn pair() -> (Connection, Connection) {
        (Connection::new(ms(0)), Connection::new(ms(0)))
    }

    #[test]
    fn unreliable_roundtrip() {
        let (mut a, mut b) = pair();
        a.send(1, b"hello", false, ms(0)).unwrap();
        pump(&mut a, &mut b, ms(1), |_| false);
        assert_eq!(
            b.recv(),
            Some(Incoming {
                channel: 1,
                data: b"hello".to_vec()
            })
        );
        assert_eq!(b.recv(), None);
        // nothing to ack
        assert!(drain(&mut b).is_empty());
    }

    #[test]
    fn reliable_roundtrip_is_acked() {
        let (mut a, mut b) = pair();
        a.send(0, b"hi", true, ms(0)).unwrap();
        assert_eq!(a.unacked(0), 1);
        pump(&mut a, &mut b, ms(10), |_| false);
        assert_eq!(b.recv().map(|i| i.data), Some(b"hi".to_vec()));
        pump(&mut b, &mut a, ms(20), |_| false);
        assert_eq!(a.unacked(0), 0);
    }

    #[test]
    fn large_reliable_payload_is_split_and_reassembled() {
        let (mut a, mut b) = pair();
        let payload: Vec<u8> = (0..=255).cycle().take(10_000).collect();
        a.send(2, &payload, true, ms(0)).unwrap();
        let datagrams = drain(&mut a);
        assert!(datagrams.len() > 20);
        assert!(datagrams.iter().all(|d| d.len() <= MAX_PACKET_SIZE));
        for d in &datagrams {
            b.handle_datagram(d, ms(1)).unwrap();
        }
        assert_eq!(
            b.recv(),
            Some(Incoming {
                channel: 2,
                data: payload
            })
        );
    }

    #[test]
    fn large_payload_beyond_window_drains_as_acks_arrive() {
        let (mut a, mut b) = pair();
        // far more chunks than the initial send window of 64
        let payload = vec![9u8; 100_000];
        a.send(0, &payload, true, ms(0)).unwrap();
        assert_eq!(a.unacked(0), 64);
        let mut now = 0;
        for _ in 0..100 {
            now += 10;
            pump(&mut a, &mut b, ms(now), |_| false);
            now += 10;
            pump(&mut b, &mut a, ms(now), |_| false);
            if b.recv().is_some() {
                assert_eq!(a.unacked(0), 0);
                return;
            }
        }
        panic!("payload never delivered");
    }

    #[test]
    fn lost_reliable_packet_is_retransmitted() {
        let (mut a, mut b) = pair();
        a.send(0, b"x", true, ms(0)).unwrap();
        pump(&mut a, &mut b, ms(1), |_| true); // dropped
        assert_eq!(b.recv(), None);

        a.handle_timeout(ms(500));
        pump(&mut a, &mut b, ms(501), |_| false);
        assert_eq!(b.recv().map(|i| i.data), Some(b"x".to_vec()));
        pump(&mut b, &mut a, ms(502), |_| false);
        assert_eq!(a.unacked(0), 0);
    }

    #[test]
    fn reliable_delivery_is_ordered_despite_loss() {
        let (mut a, mut b) = pair();
        for i in 0..3u8 {
            a.send(0, &[i], true, ms(0)).unwrap();
        }
        // drop the first of three datagrams
        pump(&mut a, &mut b, ms(1), |i| i == 0);
        assert_eq!(b.recv(), None); // 1 and 2 are held back
        pump(&mut b, &mut a, ms(2), |_| false);

        a.handle_timeout(ms(500));
        pump(&mut a, &mut b, ms(501), |_| false);
        let got: Vec<u8> = std::iter::from_fn(|| b.recv()).map(|i| i.data[0]).collect();
        assert_eq!(got, vec![0, 1, 2]);
    }

    #[test]
    fn set_peer_id_is_applied_and_used_for_outgoing_packets() {
        let mut c = Connection::new(ms(0));
        assert_eq!(c.peer_id(), PEER_ID_UNASSIGNED);
        let dgram = Packet {
            peer_id: 1,
            channel: 0,
            body: Body::Reliable {
                seqnum: super::super::reliable::SEQNUM_INITIAL,
                inner: Box::new(Body::Control(Control::SetPeerId(7))),
            },
        }
        .encode();
        c.handle_datagram(&dgram, ms(1)).unwrap();
        assert_eq!(c.peer_id(), 7);

        // the ack for it goes out stamped with the new peer id
        let ack = Packet::decode(&c.poll_transmit().unwrap()).unwrap();
        assert_eq!(ack.peer_id, 7);
        assert_eq!(ack.body, Body::Control(Control::Ack(65500)));
        // no game payload was produced
        assert_eq!(c.recv(), None);
    }

    #[test]
    fn remote_disconnect_closes() {
        let (mut a, mut b) = pair();
        a.disconnect();
        assert_eq!(a.state(), State::Closed(CloseReason::Local));
        pump(&mut a, &mut b, ms(1), |_| false);
        assert_eq!(b.state(), State::Closed(CloseReason::Remote));
        assert_eq!(b.send(0, b"x", true, ms(2)), Err(ConnError::Closed));
        assert_eq!(a.send(0, b"x", true, ms(2)), Err(ConnError::Closed));
        assert_eq!(b.next_timeout(), None);
    }

    #[test]
    fn times_out_without_traffic() {
        let mut c = Connection::new(ms(0));
        c.handle_timeout(DEFAULT_TIMEOUT - ms(1));
        assert_eq!(c.state(), State::Open);
        c.handle_timeout(DEFAULT_TIMEOUT);
        assert_eq!(c.state(), State::Closed(CloseReason::TimedOut));
    }

    #[test]
    fn receiving_traffic_postpones_timeout() {
        let (mut a, mut b) = pair();
        a.send(0, b"x", false, ms(0)).unwrap();
        pump(&mut a, &mut b, ms(20_000), |_| false);
        b.handle_timeout(ms(40_000));
        assert_eq!(b.state(), State::Open);
        b.handle_timeout(ms(50_000));
        assert_eq!(b.state(), State::Closed(CloseReason::TimedOut));
    }

    #[test]
    fn idle_connection_sends_reliable_keepalive_ping_on_channel_0() {
        let mut c = Connection::new(ms(0));
        c.handle_timeout(PING_INTERVAL - ms(1));
        assert!(c.poll_transmit().is_none());
        c.handle_timeout(PING_INTERVAL);
        let p = Packet::decode(&c.poll_transmit().unwrap()).unwrap();
        assert_eq!(p.channel, 0);
        assert!(matches!(
            p.body,
            Body::Reliable { ref inner, .. } if **inner == Body::Control(Control::Ping)
        ));
        // timer restarted
        c.handle_timeout(PING_INTERVAL + ms(1));
        assert!(c.poll_transmit().is_none());
    }

    #[test]
    fn ping_is_acked_and_keeps_connection_alive() {
        let (mut a, mut b) = pair();
        let mut now = 0;
        // 40s of idle time: both sides ping, ack, and never time out
        for _ in 0..40 {
            now += 1000;
            a.handle_timeout(ms(now));
            b.handle_timeout(ms(now));
            pump(&mut a, &mut b, ms(now), |_| false);
            pump(&mut b, &mut a, ms(now), |_| false);
        }
        assert_eq!(a.state(), State::Open);
        assert_eq!(b.state(), State::Open);
        assert_eq!(a.unacked(0), 0);
        assert_eq!(a.recv(), None); // pings are not game payloads
    }

    #[test]
    fn unacked_reliable_packet_times_out_even_with_other_traffic() {
        let (mut a, mut b) = pair();
        a.send(0, b"x", true, ms(0)).unwrap();
        drain(&mut a); // never reaches b, so never acked
        let mut now = 0;
        while now < 29_000 {
            now += 1000;
            // b keeps sending unreliable traffic that a receives
            b.send(1, b"hb", false, ms(now)).unwrap();
            pump(&mut b, &mut a, ms(now), |_| false);
            a.handle_timeout(ms(now));
            drain(&mut a);
            assert_eq!(a.state(), State::Open, "at {now}");
        }
        a.handle_timeout(DEFAULT_TIMEOUT);
        assert_eq!(a.state(), State::Closed(CloseReason::TimedOut));
    }

    #[test]
    fn connect_sends_luanti_style_initial_packet() {
        let mut c = Connection::new(ms(0));
        c.connect(ms(0)).unwrap();
        // protocol id, sender peer id 0, channel 0, RELIABLE(65500) { ORIGINAL }
        let expected = [
            0x4f, 0x45, 0x74, 0x03, 0x00, 0x00, 0x00, 0x03, 0xff, 0xdc, 0x01,
        ];
        assert_eq!(c.poll_transmit().unwrap(), expected);
        assert!(c.poll_transmit().is_none());
        assert_eq!(c.unacked(0), 1);
    }

    #[test]
    fn peer_id_is_only_accepted_once() {
        let mut c = Connection::new(ms(0));
        let set = |seqnum, id| {
            Packet {
                peer_id: PEER_ID_SERVER,
                channel: 0,
                body: Body::Reliable {
                    seqnum,
                    inner: Box::new(Body::Control(Control::SetPeerId(id))),
                },
            }
            .encode()
        };
        c.handle_datagram(&set(65500, 7), ms(1)).unwrap();
        c.handle_datagram(&set(65501, 9), ms(2)).unwrap();
        assert_eq!(c.peer_id(), 7);
    }

    #[test]
    fn next_timeout_tracks_earliest_timer() {
        let mut c = Connection::new(ms(0));
        assert_eq!(c.next_timeout(), Some(PING_INTERVAL));
        c.send(0, b"x", true, ms(100)).unwrap();
        // retransmit (500ms initial RTO) comes before the next ping
        assert_eq!(c.next_timeout(), Some(ms(600)));
    }

    #[test]
    fn bad_input_is_rejected_without_panicking() {
        let mut c = Connection::new(ms(0));
        assert!(matches!(
            c.handle_datagram(&[1, 2, 3], ms(1)),
            Err(ConnError::Decode(_))
        ));
        let mut bad_channel = PROTOCOL_ID.to_be_bytes().to_vec();
        bad_channel.extend_from_slice(&[0, 1, 9, 1, 0]);
        assert_eq!(
            c.handle_datagram(&bad_channel, ms(1)),
            Err(ConnError::BadChannel(9))
        );
        assert_eq!(c.send(9, b"x", false, ms(1)), Err(ConnError::BadChannel(9)));
        // malformed split chunk (count of zero)
        let split = Packet {
            peer_id: 1,
            channel: 0,
            body: Body::Split {
                seqnum: 0,
                chunk_count: 0,
                chunk_num: 0,
                data: vec![],
            },
        }
        .encode();
        assert!(matches!(
            c.handle_datagram(&split, ms(1)),
            Err(ConnError::Split(_))
        ));
        assert_eq!(c.state(), State::Open);
    }

    #[test]
    fn bad_datagram_does_not_reset_timeout() {
        let mut c = Connection::new(ms(0));
        let _ = c.handle_datagram(&[0xFF; 3], ms(25_000));
        c.handle_timeout(ms(30_000));
        assert_eq!(c.state(), State::Closed(CloseReason::TimedOut));
    }

    #[test]
    fn send_queue_is_bounded() {
        let config = Config {
            max_queued: 100,
            ..Config::default()
        };
        let mut c = Connection::with_config(config, ms(0));
        // fill the window of 64 in flight, then the queue
        for _ in 0..164 {
            c.send(0, b"x", true, ms(0)).unwrap();
        }
        assert_eq!(c.send(0, b"x", true, ms(0)), Err(ConnError::SendQueueFull));
    }
}
