//! Reliable delivery for one channel: sequencing, acks, and retransmission.
//!
//! Sequence numbers are `u16` and wrap. A packet is "ahead" of an expected
//! number when the wrapping difference is below [`WINDOW`].
//!
//! Constants marked "verified" were checked against Luanti 5.18.0
//! (`src/network/mtp/internal.h`).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::Duration;

use ferris_luanti_proto::transport::packet::Body;

/// First reliable sequence number used on a channel.
///
/// Luanti's `SEQNUM_INITIAL` (verified).
pub const SEQNUM_INITIAL: u16 = 65500;

/// Size of the sequence number window used to tell "ahead" from "old".
///
/// Luanti's `MAX_RELIABLE_WINDOW_SIZE`, the window it accepts from peers
/// (verified).
pub const WINDOW: u16 = 0x8000;

/// Initial number of unacknowledged packets allowed in flight.
///
/// Luanti's `START_RELIABLE_WINDOW_SIZE` (verified).
pub const START_IN_FLIGHT: usize = 64;

/// Largest number of unacknowledged packets Luanti will send.
///
/// Luanti's `MAX_RELIABLE_WINDOW_SIZE_SEND` (verified).
pub const MAX_IN_FLIGHT: usize = 2048;

/// Smallest send window Luanti will use (`MIN_RELIABLE_WINDOW_SIZE`,
/// verified).
pub const MIN_IN_FLIGHT: usize = 32;

/// Retransmission timeout used before any RTT has been measured.
///
/// Luanti's initial `resend_timeout` (verified).
pub const DEFAULT_RTO: Duration = Duration::from_millis(500);

/// Lower bound for the retransmission timeout (`RESEND_TIMEOUT_MIN`, verified).
pub const RTO_MIN: Duration = Duration::from_millis(100);

/// Upper bound for the base retransmission timeout (`RESEND_TIMEOUT_MAX`,
/// verified).
pub const RTO_MAX: Duration = Duration::from_secs(2);

/// Multiplier applied to the measured RTT (`RESEND_TIMEOUT_FACTOR`, verified).
pub const RTO_RTT_FACTOR: f64 = 2.0;

/// Backoff applied per resend (`RESEND_SCALE_BASE`, verified).
pub const RESEND_BACKOFF: f64 = 1.5;

/// Default maximum number of out-of-order packets buffered by a receiver.
pub const DEFAULT_MAX_BUFFERED: usize = 1024;

/// The result of handing a reliable packet to a [`ReliableReceiver`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Received {
    /// Sequence number to acknowledge, if the packet should be acked.
    pub ack: Option<u16>,
    /// Bodies now ready for delivery, in order.
    pub delivered: Vec<Body>,
}

/// Receiving half of a reliable channel.
#[derive(Debug, Clone)]
pub struct ReliableReceiver {
    next: u16,
    buffered: HashMap<u16, Body>,
    max_buffered: usize,
}

impl Default for ReliableReceiver {
    fn default() -> Self {
        Self::new()
    }
}

impl ReliableReceiver {
    /// Creates a receiver expecting [`SEQNUM_INITIAL`] first.
    pub fn new() -> Self {
        Self::with_limits(SEQNUM_INITIAL, DEFAULT_MAX_BUFFERED)
    }

    /// Creates a receiver expecting `first` next, buffering at most
    /// `max_buffered` out-of-order packets.
    pub fn with_limits(first: u16, max_buffered: usize) -> Self {
        Self {
            next: first,
            buffered: HashMap::new(),
            max_buffered,
        }
    }

    /// The next sequence number this receiver will deliver.
    pub fn next_expected(&self) -> u16 {
        self.next
    }

    /// Number of out-of-order packets currently buffered.
    pub fn buffered(&self) -> usize {
        self.buffered.len()
    }

    /// Processes a reliable packet.
    ///
    /// Duplicates of already-delivered packets are re-acked but not delivered
    /// again. Packets ahead of the expected number are buffered until the gap
    /// fills. If the buffer is full the packet is dropped *without* an ack, so
    /// the sender will retransmit it later.
    pub fn receive(&mut self, seqnum: u16, body: Body) -> Received {
        let ahead = seqnum.wrapping_sub(self.next);
        if ahead >= WINDOW {
            return Received {
                ack: Some(seqnum),
                delivered: Vec::new(),
            };
        }
        if ahead == 0 {
            let mut delivered = vec![body];
            self.next = self.next.wrapping_add(1);
            while let Some(b) = self.buffered.remove(&self.next) {
                delivered.push(b);
                self.next = self.next.wrapping_add(1);
            }
            return Received {
                ack: Some(seqnum),
                delivered,
            };
        }
        if self.buffered.contains_key(&seqnum) {
            return Received {
                ack: Some(seqnum),
                delivered: Vec::new(),
            };
        }
        if self.buffered.len() >= self.max_buffered {
            return Received::default();
        }
        self.buffered.insert(seqnum, body);
        Received {
            ack: Some(seqnum),
            delivered: Vec::new(),
        }
    }
}

/// Errors from [`ReliableSender::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// Too many packets are awaiting acknowledgement.
    WindowFull,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowFull => write!(f, "reliable send window is full"),
        }
    }
}

impl std::error::Error for SendError {}

#[derive(Debug, Clone)]
struct InFlight {
    seqnum: u16,
    body: Body,
    first_sent: Duration,
    last_sent: Duration,
    resend_count: u32,
}

/// Sending half of a reliable channel.
///
/// Retransmission timing follows Luanti: the base timeout is twice the
/// smoothed RTT (clamped to [`RTO_MIN`]..=[`RTO_MAX`]) and each resend of the
/// same packet multiplies the wait by [`RESEND_BACKOFF`]. RTT is sampled only
/// from packets that were never retransmitted (Karn's algorithm). The
/// smoothing (an 7/8 moving average) is Ferris Luanti's own choice.
///
/// [`ReliableSender::new`] uses an adaptive send window between
/// [`MIN_IN_FLIGHT`] and [`MAX_IN_FLIGHT`] (Luanti's verified bounds): it
/// grows by one packet per packet acked without a retransmit and halves when
/// a timeout fires. That policy is Ferris Luanti's own; the receiver accepts a far
/// larger window, so it is wire-compatible. [`ReliableSender::with_limits`]
/// uses a fixed window instead.
#[derive(Debug, Clone)]
pub struct ReliableSender {
    next: u16,
    in_flight: VecDeque<InFlight>,
    window: usize,
    min_window: usize,
    max_window: usize,
    base_rto: Duration,
    avg_rtt: Option<Duration>,
}

impl Default for ReliableSender {
    fn default() -> Self {
        Self::new()
    }
}

impl ReliableSender {
    /// Creates a sender starting at [`SEQNUM_INITIAL`] with an adaptive send
    /// window starting at [`START_IN_FLIGHT`].
    pub fn new() -> Self {
        let mut sender = Self::with_limits(SEQNUM_INITIAL, START_IN_FLIGHT, DEFAULT_RTO);
        sender.min_window = MIN_IN_FLIGHT;
        sender.max_window = MAX_IN_FLIGHT;
        sender
    }

    /// Creates a sender with explicit first sequence number, a *fixed*
    /// in-flight limit, and initial retransmission timeout.
    pub fn with_limits(first: u16, max_in_flight: usize, rto: Duration) -> Self {
        Self {
            next: first,
            in_flight: VecDeque::new(),
            window: max_in_flight,
            min_window: max_in_flight,
            max_window: max_in_flight,
            base_rto: rto,
            avg_rtt: None,
        }
    }

    /// Number of packets awaiting acknowledgement.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Whether another packet may be sent right now.
    pub fn can_send(&self) -> bool {
        self.in_flight.len() < self.window
    }

    /// The current send window, in packets.
    pub fn window(&self) -> usize {
        self.window
    }

    /// The smoothed round-trip time, once at least one has been measured.
    pub fn smoothed_rtt(&self) -> Option<Duration> {
        self.avg_rtt
    }

    /// The current base retransmission timeout (before per-packet backoff).
    pub fn base_rto(&self) -> Duration {
        self.base_rto
    }

    fn timeout_for(&self, resend_count: u32) -> Duration {
        let exp = i32::try_from(resend_count.min(16)).unwrap_or(16);
        self.base_rto.mul_f64(RESEND_BACKOFF.powi(exp))
    }

    /// Wraps `body` in a reliable packet and starts tracking it.
    ///
    /// `body` should not itself be [`Body::Reliable`]. Returns the body to
    /// transmit now.
    pub fn send(&mut self, body: Body, now: Duration) -> Result<Body, SendError> {
        if !self.can_send() {
            return Err(SendError::WindowFull);
        }
        let seqnum = self.next;
        self.next = self.next.wrapping_add(1);
        self.in_flight.push_back(InFlight {
            seqnum,
            body: body.clone(),
            first_sent: now,
            last_sent: now,
            resend_count: 0,
        });
        Ok(Body::Reliable {
            seqnum,
            inner: Box::new(body),
        })
    }

    /// Handles an acknowledgement received at `now`. Returns `true` if it
    /// matched a packet in flight; unknown or duplicate acks return `false`.
    pub fn ack(&mut self, seqnum: u16, now: Duration) -> bool {
        let Some(i) = self.in_flight.iter().position(|p| p.seqnum == seqnum) else {
            return false;
        };
        if let Some(p) = self.in_flight.remove(i)
            && p.resend_count == 0
        {
            self.report_rtt(now.saturating_sub(p.first_sent));
            self.window = (self.window + 1).min(self.max_window);
        }
        true
    }

    fn report_rtt(&mut self, sample: Duration) {
        let avg = match self.avg_rtt {
            None => sample,
            Some(avg) => (avg.mul_f64(7.0) + sample).div_f64(8.0),
        };
        self.avg_rtt = Some(avg);
        self.base_rto = avg.mul_f64(RTO_RTT_FACTOR).clamp(RTO_MIN, RTO_MAX);
    }

    /// How long the longest-waiting unacknowledged packet has been in flight.
    ///
    /// Retransmissions do not reset this, so it measures time since the
    /// packet was first sent.
    pub fn oldest_unacked_age(&self, now: Duration) -> Option<Duration> {
        self.in_flight
            .iter()
            .map(|p| now.saturating_sub(p.first_sent))
            .max()
    }

    /// Returns packets whose timeout has elapsed, ready to be re-sent, and
    /// restarts their timers with backoff.
    pub fn poll_retransmit(&mut self, now: Duration) -> Vec<Body> {
        let due: Vec<usize> = self
            .in_flight
            .iter()
            .enumerate()
            .filter(|(_, p)| now.saturating_sub(p.last_sent) >= self.timeout_for(p.resend_count))
            .map(|(i, _)| i)
            .collect();
        if !due.is_empty() {
            self.window = (self.window / 2).max(self.min_window);
        }
        let mut out = Vec::with_capacity(due.len());
        for i in due {
            if let Some(p) = self.in_flight.get_mut(i) {
                p.last_sent = now;
                p.resend_count = p.resend_count.saturating_add(1);
                out.push(Body::Reliable {
                    seqnum: p.seqnum,
                    inner: Box::new(p.body.clone()),
                });
            }
        }
        out
    }

    /// The time at which [`poll_retransmit`](Self::poll_retransmit) will next
    /// have work to do, if anything is in flight.
    pub fn next_timeout(&self) -> Option<Duration> {
        self.in_flight
            .iter()
            .map(|p| p.last_sent + self.timeout_for(p.resend_count))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(n: u8) -> Body {
        Body::Original(vec![n])
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn receiver_in_order() {
        let mut r = ReliableReceiver::with_limits(10, 8);
        let got = r.receive(10, b(1));
        assert_eq!(got.ack, Some(10));
        assert_eq!(got.delivered, vec![b(1)]);
        assert_eq!(r.next_expected(), 11);
    }

    #[test]
    fn receiver_reorders() {
        let mut r = ReliableReceiver::with_limits(10, 8);
        let got = r.receive(12, b(3));
        assert_eq!((got.ack, got.delivered.len()), (Some(12), 0));
        let got = r.receive(11, b(2));
        assert_eq!((got.ack, got.delivered.len()), (Some(11), 0));
        assert_eq!(r.buffered(), 2);
        let got = r.receive(10, b(1));
        assert_eq!(got.delivered, vec![b(1), b(2), b(3)]);
        assert_eq!(r.next_expected(), 13);
        assert_eq!(r.buffered(), 0);
    }

    #[test]
    fn receiver_duplicates_are_reacked_not_redelivered() {
        let mut r = ReliableReceiver::with_limits(10, 8);
        r.receive(10, b(1));
        let dup = r.receive(10, b(1));
        assert_eq!(dup.ack, Some(10));
        assert!(dup.delivered.is_empty());
        r.receive(12, b(3));
        let dup = r.receive(12, b(3));
        assert_eq!(dup.ack, Some(12));
        assert_eq!(r.buffered(), 1);
    }

    #[test]
    fn receiver_wraps() {
        let mut r = ReliableReceiver::with_limits(65535, 8);
        assert_eq!(r.receive(0, b(2)).delivered.len(), 0);
        let got = r.receive(65535, b(1));
        assert_eq!(got.delivered, vec![b(1), b(2)]);
        assert_eq!(r.next_expected(), 1);
    }

    #[test]
    fn receiver_full_buffer_drops_without_ack() {
        let mut r = ReliableReceiver::with_limits(0, 1);
        assert_eq!(r.receive(5, b(5)).ack, Some(5));
        assert_eq!(r.receive(6, b(6)), Received::default());
        assert_eq!(r.buffered(), 1);
    }

    #[test]
    fn sender_assigns_sequential_numbers_and_wraps() {
        let mut s = ReliableSender::with_limits(65535, 8, ms(100));
        let seqs: Vec<u16> = (0..3)
            .map(|i| match s.send(b(i), ms(0)).unwrap() {
                Body::Reliable { seqnum, .. } => seqnum,
                other => panic!("not reliable: {other:?}"),
            })
            .collect();
        assert_eq!(seqs, vec![65535, 0, 1]);
        assert_eq!(s.in_flight(), 3);
    }

    #[test]
    fn sender_window_full() {
        let mut s = ReliableSender::with_limits(0, 2, ms(100));
        s.send(b(1), ms(0)).unwrap();
        s.send(b(2), ms(0)).unwrap();
        assert!(!s.can_send());
        assert_eq!(s.send(b(3), ms(0)), Err(SendError::WindowFull));
        assert!(s.ack(0, ms(1)));
        assert!(s.can_send());
        assert!(s.send(b(3), ms(1)).is_ok());
    }

    #[test]
    fn sender_ack_unknown_is_noop() {
        let mut s = ReliableSender::with_limits(0, 2, ms(100));
        s.send(b(1), ms(0)).unwrap();
        assert!(!s.ack(7, ms(1)));
        assert!(s.ack(0, ms(1)));
        assert!(!s.ack(0, ms(2)));
        assert_eq!(s.in_flight(), 0);
    }

    #[test]
    fn sender_retransmits_with_backoff() {
        let mut s = ReliableSender::with_limits(0, 8, ms(100));
        s.send(b(1), ms(0)).unwrap();
        s.send(b(2), ms(50)).unwrap();
        assert!(s.poll_retransmit(ms(99)).is_empty());
        assert_eq!(s.next_timeout(), Some(ms(100)));

        let re = s.poll_retransmit(ms(100));
        assert_eq!(re.len(), 1);
        assert!(matches!(re[0], Body::Reliable { seqnum: 0, .. }));
        // packet 0 now waits 150ms (100 * 1.5) -> due 250; packet 1 due 150
        assert_eq!(s.next_timeout(), Some(ms(150)));
        assert!(s.poll_retransmit(ms(149)).is_empty());

        let re = s.poll_retransmit(ms(150));
        assert_eq!(re.len(), 1);
        assert!(matches!(re[0], Body::Reliable { seqnum: 1, .. }));
        assert_eq!(s.next_timeout(), Some(ms(250)));
    }

    #[test]
    fn acked_packets_are_not_retransmitted() {
        let mut s = ReliableSender::with_limits(0, 8, ms(100));
        s.send(b(1), ms(0)).unwrap();
        s.ack(0, ms(10));
        assert!(s.poll_retransmit(ms(1000)).is_empty());
        assert_eq!(s.next_timeout(), None);
    }

    #[test]
    fn rtt_sets_timeout_clamped() {
        let mut s = ReliableSender::with_limits(0, 8, ms(500));
        s.send(b(1), ms(0)).unwrap();
        s.ack(0, ms(80));
        assert_eq!(s.smoothed_rtt(), Some(ms(80)));
        assert_eq!(s.base_rto(), ms(160));

        // very fast link clamps to the minimum
        let mut s = ReliableSender::with_limits(0, 8, ms(500));
        s.send(b(1), ms(0)).unwrap();
        s.ack(0, ms(1));
        assert_eq!(s.base_rto(), RTO_MIN);

        // very slow link clamps to the maximum
        let mut s = ReliableSender::with_limits(0, 8, ms(500));
        s.send(b(1), ms(0)).unwrap();
        s.ack(0, ms(5000));
        assert_eq!(s.base_rto(), RTO_MAX);
    }

    #[test]
    fn adaptive_window_grows_on_clean_acks_and_halves_on_timeout() {
        let mut s = ReliableSender::new();
        assert_eq!(s.window(), START_IN_FLIGHT);
        for i in 0..10u64 {
            s.send(b(0), ms(i)).unwrap();
        }
        for k in 0..10u16 {
            s.ack(SEQNUM_INITIAL.wrapping_add(k), ms(20));
        }
        assert_eq!(s.window(), START_IN_FLIGHT + 10);

        s.send(b(1), ms(30)).unwrap();
        assert_eq!(s.poll_retransmit(ms(30) + DEFAULT_RTO).len(), 1);
        assert_eq!(s.window(), (START_IN_FLIGHT + 10) / 2);
    }

    #[test]
    fn adaptive_window_respects_bounds() {
        let mut s = ReliableSender::new();
        // repeated timeouts shrink to the floor, never below
        s.send(b(0), ms(0)).unwrap();
        let mut now = ms(0);
        for _ in 0..12 {
            now += Duration::from_secs(60);
            s.poll_retransmit(now);
        }
        assert_eq!(s.window(), MIN_IN_FLIGHT);

        // clean acks grow to the cap, never above
        let mut s = ReliableSender::new();
        let mut seq = SEQNUM_INITIAL;
        for _ in 0..(MAX_IN_FLIGHT * 2) {
            s.send(b(0), ms(0)).unwrap();
            s.ack(seq, ms(1));
            seq = seq.wrapping_add(1);
        }
        assert_eq!(s.window(), MAX_IN_FLIGHT);
    }

    #[test]
    fn with_limits_window_is_fixed() {
        let mut s = ReliableSender::with_limits(0, 4, ms(100));
        s.send(b(0), ms(0)).unwrap();
        s.ack(0, ms(1));
        assert_eq!(s.window(), 4);
        s.send(b(0), ms(2)).unwrap();
        s.poll_retransmit(ms(1000));
        assert_eq!(s.window(), 4);
    }

    #[test]
    fn oldest_unacked_age_ignores_retransmits() {
        let mut s = ReliableSender::with_limits(0, 8, ms(100));
        assert_eq!(s.oldest_unacked_age(ms(5)), None);
        s.send(b(1), ms(10)).unwrap();
        s.send(b(2), ms(40)).unwrap();
        assert_eq!(s.poll_retransmit(ms(110)).len(), 1);
        assert_eq!(s.oldest_unacked_age(ms(200)), Some(ms(190)));
        s.ack(0, ms(210));
        assert_eq!(s.oldest_unacked_age(ms(210)), Some(ms(170)));
    }

    #[test]
    fn rtt_is_not_sampled_from_retransmitted_packets() {
        let mut s = ReliableSender::with_limits(0, 8, ms(100));
        s.send(b(1), ms(0)).unwrap();
        assert_eq!(s.poll_retransmit(ms(100)).len(), 1);
        s.ack(0, ms(120));
        assert_eq!(s.smoothed_rtt(), None);
        assert_eq!(s.base_rto(), ms(100));
    }

    #[test]
    fn rtt_is_smoothed() {
        let mut s = ReliableSender::with_limits(0, 8, ms(500));
        s.send(b(1), ms(0)).unwrap();
        s.ack(0, ms(80));
        s.send(b(2), ms(100)).unwrap();
        s.ack(1, ms(180)); // another 80ms sample
        assert_eq!(s.smoothed_rtt(), Some(ms(80)));
        s.send(b(3), ms(200)).unwrap();
        s.ack(2, ms(360)); // 160ms sample: (80*7 + 160) / 8 = 90
        assert_eq!(s.smoothed_rtt(), Some(ms(90)));
    }

    #[test]
    fn sender_to_receiver_end_to_end_with_loss() {
        let mut s = ReliableSender::with_limits(65534, 8, ms(100));
        let mut r = ReliableReceiver::with_limits(65534, 8);
        let wire: Vec<Body> = (0..4).map(|i| s.send(b(i), ms(0)).unwrap()).collect();

        let mut out = Vec::new();
        // packet #1 (index 1) is lost
        for (i, pkt) in wire.iter().enumerate() {
            if i == 1 {
                continue;
            }
            if let Body::Reliable { seqnum, inner } = pkt {
                let got = r.receive(*seqnum, (**inner).clone());
                out.extend(got.delivered);
                if let Some(a) = got.ack {
                    s.ack(a, ms(10));
                }
            }
        }
        assert_eq!(out, vec![b(0)]);
        assert_eq!(s.in_flight(), 1);

        for pkt in s.poll_retransmit(ms(100)) {
            if let Body::Reliable { seqnum, inner } = pkt {
                let got = r.receive(seqnum, *inner);
                out.extend(got.delivered);
                if let Some(a) = got.ack {
                    s.ack(a, ms(110));
                }
            }
        }
        assert_eq!(out, vec![b(0), b(1), b(2), b(3)]);
        assert_eq!(s.in_flight(), 0);
    }
}
