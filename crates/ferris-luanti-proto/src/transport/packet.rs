//! Encoding and decoding of the transport-layer packet framing.
//!
//! Wire layout (all integers big-endian), per Luanti's `doc/protocol.txt`:
//!
//! ```text
//! u32 protocol_id   (0x4F457403)
//! u16 sender_peer_id
//! u8  channel
//! u8  packet_type   (0 Control, 1 Original, 2 Split, 3 Reliable)
//! ...type-specific body
//! ```

use std::fmt;

/// Magic number that begins every Luanti transport packet.
pub const PROTOCOL_ID: u32 = 0x4F45_7403;

/// Size of the fixed header (protocol id, peer id, channel).
pub const HEADER_LEN: usize = 7;

/// Errors produced while decoding a packet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DecodeError {
    /// The input ended before the packet was complete.
    Truncated,
    /// The protocol id did not match [`PROTOCOL_ID`].
    BadProtocolId(u32),
    /// Unknown packet type byte.
    UnknownPacketType(u8),
    /// Unknown control packet type byte.
    UnknownControlType(u8),
    /// A reliable packet wrapped another reliable packet.
    NestedReliable,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "packet truncated"),
            Self::BadProtocolId(id) => write!(f, "bad protocol id {id:#010x}"),
            Self::UnknownPacketType(t) => write!(f, "unknown packet type {t}"),
            Self::UnknownControlType(t) => write!(f, "unknown control type {t}"),
            Self::NestedReliable => write!(f, "reliable packet nested in reliable packet"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// A control message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Control {
    /// Acknowledges a reliable packet by sequence number.
    Ack(u16),
    /// Server assigns the client its peer id.
    SetPeerId(u16),
    /// Keepalive.
    Ping,
    /// Connection is being closed.
    Disconnect,
}

/// The body of a packet, after the fixed header.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Body {
    /// Control message.
    Control(Control),
    /// Unreliable, unsplit payload (a game command).
    Original(Vec<u8>),
    /// One chunk of a split payload.
    Split {
        /// Sequence number identifying the split message.
        seqnum: u16,
        /// Total number of chunks.
        chunk_count: u16,
        /// Index of this chunk.
        chunk_num: u16,
        /// Chunk data.
        data: Vec<u8>,
    },
    /// A reliable wrapper around another (non-reliable) body.
    Reliable {
        /// Reliable sequence number.
        seqnum: u16,
        /// The wrapped body.
        inner: Box<Body>,
    },
}

/// A complete transport packet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Packet {
    /// Peer id of the sender.
    pub peer_id: u16,
    /// Channel number.
    pub channel: u8,
    /// Packet body.
    pub body: Body,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.0.len() < n {
            return Err(DecodeError::Truncated);
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }
}

impl Packet {
    /// Decodes a packet from a received datagram.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader(bytes);
        let id = r.u32()?;
        if id != PROTOCOL_ID {
            return Err(DecodeError::BadProtocolId(id));
        }
        let peer_id = r.u16()?;
        let channel = r.u8()?;
        let body = decode_body(&mut r, false)?;
        Ok(Self {
            peer_id,
            channel,
            body,
        })
    }

    /// Encodes the packet into a datagram.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + 1);
        out.extend_from_slice(&PROTOCOL_ID.to_be_bytes());
        out.extend_from_slice(&self.peer_id.to_be_bytes());
        out.push(self.channel);
        encode_body(&self.body, &mut out);
        out
    }
}

fn decode_body(r: &mut Reader<'_>, in_reliable: bool) -> Result<Body, DecodeError> {
    match r.u8()? {
        0 => match r.u8()? {
            0 => Ok(Body::Control(Control::Ack(r.u16()?))),
            1 => Ok(Body::Control(Control::SetPeerId(r.u16()?))),
            2 => Ok(Body::Control(Control::Ping)),
            3 => Ok(Body::Control(Control::Disconnect)),
            t => Err(DecodeError::UnknownControlType(t)),
        },
        1 => Ok(Body::Original(r.rest().to_vec())),
        2 => {
            let seqnum = r.u16()?;
            let chunk_count = r.u16()?;
            let chunk_num = r.u16()?;
            Ok(Body::Split {
                seqnum,
                chunk_count,
                chunk_num,
                data: r.rest().to_vec(),
            })
        }
        3 => {
            if in_reliable {
                return Err(DecodeError::NestedReliable);
            }
            let seqnum = r.u16()?;
            let inner = Box::new(decode_body(r, true)?);
            Ok(Body::Reliable { seqnum, inner })
        }
        t => Err(DecodeError::UnknownPacketType(t)),
    }
}

fn encode_body(body: &Body, out: &mut Vec<u8>) {
    match body {
        Body::Control(c) => {
            out.push(0);
            match c {
                Control::Ack(n) => {
                    out.push(0);
                    out.extend_from_slice(&n.to_be_bytes());
                }
                Control::SetPeerId(n) => {
                    out.push(1);
                    out.extend_from_slice(&n.to_be_bytes());
                }
                Control::Ping => out.push(2),
                Control::Disconnect => out.push(3),
            }
        }
        Body::Original(data) => {
            out.push(1);
            out.extend_from_slice(data);
        }
        Body::Split {
            seqnum,
            chunk_count,
            chunk_num,
            data,
        } => {
            out.push(2);
            out.extend_from_slice(&seqnum.to_be_bytes());
            out.extend_from_slice(&chunk_count.to_be_bytes());
            out.extend_from_slice(&chunk_num.to_be_bytes());
            out.extend_from_slice(data);
        }
        Body::Reliable { seqnum, inner } => {
            out.push(3);
            out.extend_from_slice(&seqnum.to_be_bytes());
            encode_body(inner, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(peer_id: u16, channel: u8, body: Body) -> Packet {
        Packet {
            peer_id,
            channel,
            body,
        }
    }

    fn roundtrip(p: Packet) {
        assert_eq!(Packet::decode(&p.encode()).unwrap(), p);
    }

    #[test]
    fn roundtrips() {
        roundtrip(pkt(1, 0, Body::Control(Control::Ack(513))));
        roundtrip(pkt(0, 2, Body::Control(Control::SetPeerId(7))));
        roundtrip(pkt(9, 1, Body::Control(Control::Ping)));
        roundtrip(pkt(9, 1, Body::Control(Control::Disconnect)));
        roundtrip(pkt(3, 0, Body::Original(vec![1, 2, 3])));
        roundtrip(pkt(
            3,
            0,
            Body::Split {
                seqnum: 65000,
                chunk_count: 4,
                chunk_num: 2,
                data: vec![9; 10],
            },
        ));
        roundtrip(pkt(
            3,
            0,
            Body::Reliable {
                seqnum: 65500,
                inner: Box::new(Body::Original(vec![0, 2, 5])),
            },
        ));
    }

    #[test]
    fn known_bytes() {
        let bytes = [
            0x4F, 0x45, 0x74, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x02,
        ];
        let p = Packet::decode(&bytes).unwrap();
        assert_eq!(p, pkt(1, 0, Body::Control(Control::Ack(0x0102))));
        assert_eq!(p.encode(), bytes);
    }

    #[test]
    fn bad_protocol_id() {
        let bytes = [0, 0, 0, 1, 0, 0, 0, 1];
        assert_eq!(Packet::decode(&bytes), Err(DecodeError::BadProtocolId(1)));
    }

    #[test]
    fn truncated_at_every_length() {
        let full = pkt(
            3,
            0,
            Body::Reliable {
                seqnum: 1,
                inner: Box::new(Body::Split {
                    seqnum: 1,
                    chunk_count: 2,
                    chunk_num: 0,
                    data: vec![],
                }),
            },
        )
        .encode();
        for len in 0..full.len() {
            assert_eq!(
                Packet::decode(&full[..len]),
                Err(DecodeError::Truncated),
                "len {len}"
            );
        }
        assert!(Packet::decode(&full).is_ok());
    }

    #[test]
    fn unknown_types() {
        let mut b = PROTOCOL_ID.to_be_bytes().to_vec();
        b.extend_from_slice(&[0, 1, 0, 9]);
        assert_eq!(Packet::decode(&b), Err(DecodeError::UnknownPacketType(9)));
        let mut b = PROTOCOL_ID.to_be_bytes().to_vec();
        b.extend_from_slice(&[0, 1, 0, 0, 9]);
        assert_eq!(Packet::decode(&b), Err(DecodeError::UnknownControlType(9)));
    }

    #[test]
    fn nested_reliable_rejected() {
        let mut b = PROTOCOL_ID.to_be_bytes().to_vec();
        b.extend_from_slice(&[0, 1, 0, 3, 0, 1, 3, 0, 2, 1]);
        assert_eq!(Packet::decode(&b), Err(DecodeError::NestedReliable));
    }
}
