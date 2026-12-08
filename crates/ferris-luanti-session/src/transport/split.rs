//! Splitting large payloads into chunks and reassembling them.

use std::collections::HashMap;
use std::fmt;

use ferris_luanti_proto::transport::packet::Body;

/// Default cap on the total size of one reassembled payload (64 MiB).
pub const DEFAULT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Default cap on how many split messages may be incomplete at once.
pub const DEFAULT_MAX_PENDING: usize = 64;

/// Errors from splitting or reassembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SplitError {
    /// `max_chunk` was zero.
    ZeroChunkSize,
    /// The payload would need more chunks than fit in a `u16`.
    TooManyChunks,
    /// A chunk claimed a chunk count of zero.
    ZeroChunkCount,
    /// A chunk's index was not below its chunk count.
    ChunkOutOfRange,
    /// A chunk's count disagreed with earlier chunks of the same message.
    CountMismatch,
    /// The reassembled message would exceed the size limit.
    TooLarge,
    /// Too many incomplete messages are pending.
    TooManyPending,
}

impl fmt::Display for SplitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::ZeroChunkSize => "chunk size must be non-zero",
            Self::TooManyChunks => "payload needs too many chunks",
            Self::ZeroChunkCount => "chunk count is zero",
            Self::ChunkOutOfRange => "chunk index out of range",
            Self::CountMismatch => "chunk count changed within a message",
            Self::TooLarge => "reassembled message too large",
            Self::TooManyPending => "too many incomplete split messages",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for SplitError {}

/// Splits payloads into [`Body::Split`] chunks, numbering each message.
#[derive(Debug, Clone, Default)]
pub struct Splitter {
    next: u16,
}

impl Splitter {
    /// Creates a splitter whose first message uses sequence number 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// Splits `payload` into chunks of at most `max_chunk` bytes.
    ///
    /// An empty payload becomes a single empty chunk.
    pub fn split(&mut self, payload: &[u8], max_chunk: usize) -> Result<Vec<Body>, SplitError> {
        if max_chunk == 0 {
            return Err(SplitError::ZeroChunkSize);
        }
        let count = payload.len().div_ceil(max_chunk).max(1);
        let chunk_count = u16::try_from(count).map_err(|_| SplitError::TooManyChunks)?;
        let seqnum = self.next;
        self.next = self.next.wrapping_add(1);

        if payload.is_empty() {
            return Ok(vec![Body::Split {
                seqnum,
                chunk_count,
                chunk_num: 0,
                data: Vec::new(),
            }]);
        }
        Ok(payload
            .chunks(max_chunk)
            .zip(0u16..)
            .map(|(data, chunk_num)| Body::Split {
                seqnum,
                chunk_count,
                chunk_num,
                data: data.to_vec(),
            })
            .collect())
    }
}

#[derive(Debug, Clone)]
struct Partial {
    chunks: Vec<Option<Vec<u8>>>,
    received: usize,
    bytes: usize,
}

/// Reassembles [`Body::Split`] chunks into whole payloads.
///
/// Resource use is bounded: see [`DEFAULT_MAX_BYTES`] and
/// [`DEFAULT_MAX_PENDING`].
#[derive(Debug, Clone)]
pub struct Reassembler {
    partials: HashMap<u16, Partial>,
    max_pending: usize,
    max_bytes: usize,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::with_limits(DEFAULT_MAX_PENDING, DEFAULT_MAX_BYTES)
    }
}

impl Reassembler {
    /// Creates a reassembler with default limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a reassembler with explicit limits.
    pub fn with_limits(max_pending: usize, max_bytes: usize) -> Self {
        Self {
            partials: HashMap::new(),
            max_pending,
            max_bytes,
        }
    }

    /// Number of incomplete messages being held.
    pub fn pending(&self) -> usize {
        self.partials.len()
    }

    /// Adds a chunk. Returns the full payload once every chunk has arrived.
    ///
    /// Duplicate chunks are ignored. On error the offending message is
    /// discarded.
    pub fn push(
        &mut self,
        seqnum: u16,
        chunk_count: u16,
        chunk_num: u16,
        data: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, SplitError> {
        if chunk_count == 0 {
            return Err(SplitError::ZeroChunkCount);
        }
        if chunk_num >= chunk_count {
            return Err(SplitError::ChunkOutOfRange);
        }
        if !self.partials.contains_key(&seqnum) {
            if self.partials.len() >= self.max_pending {
                return Err(SplitError::TooManyPending);
            }
            self.partials.insert(
                seqnum,
                Partial {
                    chunks: vec![None; usize::from(chunk_count)],
                    received: 0,
                    bytes: 0,
                },
            );
        }
        let Some(partial) = self.partials.get_mut(&seqnum) else {
            return Ok(None);
        };
        if partial.chunks.len() != usize::from(chunk_count) {
            self.partials.remove(&seqnum);
            return Err(SplitError::CountMismatch);
        }
        let slot = &mut partial.chunks[usize::from(chunk_num)];
        if slot.is_some() {
            return Ok(None);
        }
        if partial.bytes.saturating_add(data.len()) > self.max_bytes {
            self.partials.remove(&seqnum);
            return Err(SplitError::TooLarge);
        }
        partial.bytes += data.len();
        partial.received += 1;
        *slot = Some(data);

        if partial.received < partial.chunks.len() {
            return Ok(None);
        }
        let done = self.partials.remove(&seqnum);
        Ok(done.map(|p| p.chunks.into_iter().flatten().flatten().collect()))
    }

    /// Convenience wrapper that accepts a [`Body`]. Non-split bodies are
    /// ignored and return `Ok(None)`.
    pub fn push_body(&mut self, body: Body) -> Result<Option<Vec<u8>>, SplitError> {
        match body {
            Body::Split {
                seqnum,
                chunk_count,
                chunk_num,
                data,
            } => self.push(seqnum, chunk_count, chunk_num, data),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_reassemble_in_order() {
        let payload: Vec<u8> = (0..=255).cycle().take(1000).collect();
        let chunks = Splitter::new().split(&payload, 300).unwrap();
        assert_eq!(chunks.len(), 4);
        let mut r = Reassembler::new();
        let mut out = None;
        for c in chunks {
            out = r.push_body(c).unwrap();
        }
        assert_eq!(out, Some(payload));
        assert_eq!(r.pending(), 0);
    }

    #[test]
    fn reassemble_out_of_order_and_duplicates() {
        let payload = vec![7u8; 25];
        let mut chunks = Splitter::new().split(&payload, 10).unwrap();
        chunks.reverse();
        let dup = chunks[0].clone();
        let mut r = Reassembler::new();
        assert_eq!(r.push_body(chunks[0].clone()).unwrap(), None);
        assert_eq!(r.push_body(dup).unwrap(), None);
        assert_eq!(r.push_body(chunks[1].clone()).unwrap(), None);
        assert_eq!(r.push_body(chunks[2].clone()).unwrap(), Some(payload));
    }

    #[test]
    fn exact_multiple_and_empty_payload() {
        let mut s = Splitter::new();
        assert_eq!(s.split(&[0; 20], 10).unwrap().len(), 2);
        let empty = s.split(&[], 10).unwrap();
        assert_eq!(empty.len(), 1);
        let mut r = Reassembler::new();
        assert_eq!(r.push_body(empty[0].clone()).unwrap(), Some(Vec::new()));
    }

    #[test]
    fn messages_get_distinct_seqnums_and_interleave() {
        let mut s = Splitter::new();
        let a = s.split(&[1; 20], 10).unwrap();
        let b = s.split(&[2; 20], 10).unwrap();
        let mut r = Reassembler::new();
        assert_eq!(r.push_body(a[0].clone()).unwrap(), None);
        assert_eq!(r.push_body(b[0].clone()).unwrap(), None);
        assert_eq!(r.pending(), 2);
        assert_eq!(r.push_body(b[1].clone()).unwrap(), Some(vec![2; 20]));
        assert_eq!(r.push_body(a[1].clone()).unwrap(), Some(vec![1; 20]));
    }

    #[test]
    fn split_errors() {
        let mut s = Splitter::new();
        assert_eq!(s.split(&[1], 0), Err(SplitError::ZeroChunkSize));
        assert_eq!(s.split(&vec![0; 70_000], 1), Err(SplitError::TooManyChunks));
    }

    #[test]
    fn malformed_chunks_are_rejected() {
        let mut r = Reassembler::new();
        assert_eq!(r.push(0, 0, 0, vec![]), Err(SplitError::ZeroChunkCount));
        assert_eq!(r.push(0, 2, 2, vec![]), Err(SplitError::ChunkOutOfRange));
        r.push(5, 2, 0, vec![1]).unwrap();
        assert_eq!(r.push(5, 3, 1, vec![1]), Err(SplitError::CountMismatch));
        assert_eq!(r.pending(), 0);
    }

    #[test]
    fn limits_are_enforced() {
        let mut r = Reassembler::with_limits(2, 10);
        r.push(1, 2, 0, vec![0; 4]).unwrap();
        r.push(2, 2, 0, vec![0; 4]).unwrap();
        assert_eq!(r.push(3, 2, 0, vec![0]), Err(SplitError::TooManyPending));
        assert_eq!(r.push(1, 2, 1, vec![0; 7]), Err(SplitError::TooLarge));
        assert_eq!(r.pending(), 1);
    }

    #[test]
    fn non_split_bodies_are_ignored() {
        let mut r = Reassembler::new();
        assert_eq!(r.push_body(Body::Original(vec![1])).unwrap(), None);
    }
}
