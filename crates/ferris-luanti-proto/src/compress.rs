//! Zstandard decompression for the payloads Luanti compresses.
//!
//! From protocol 48 on, Luanti compresses item and node definitions, the
//! media name table and every media file with zstd (`decompressZstd` calls
//! in `clientpackethandler.cpp`, verified). The data comes from the network,
//! so the output size is capped to defeat decompression bombs.

use std::io::Read;

use ruzstd::decoding::StreamingDecoder;

use crate::wire::WireError;

/// Largest decompressed block Ferris Luanti accepts. This is Ferris Luanti's own policy,
/// not a Luanti limit: it equals the largest long string Luanti will read
/// (64 MiB), doubled for headroom.
pub const MAX_DECOMPRESSED_SIZE: usize = 128 * 1024 * 1024;

/// Decompresses one zstd frame, failing if the result would exceed `max`
/// bytes.
pub fn zstd_decompress(data: &[u8], max: usize) -> Result<Vec<u8>, WireError> {
    let mut decoder = StreamingDecoder::new(data).map_err(|_| WireError::Decompress)?;
    let mut out = Vec::new();
    // read one byte past the limit to tell "exactly max" from "too big"
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    decoder
        .by_ref()
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|_| WireError::Decompress)?;
    if out.len() > max {
        return Err(WireError::TooLarge);
    }
    Ok(out)
}

/// Decompresses zlib data (what `compressZlib` writes), failing if the result
/// would exceed `max` bytes. Luanti still uses zlib for
/// `TOCLIENT_NODEMETA_CHANGED` (`decompressZlib` in
/// `handleCommand_NodemetaChanged`, verified).
pub fn zlib_decompress(data: &[u8], max: usize) -> Result<Vec<u8>, WireError> {
    use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_zlib_with_limit};
    decompress_to_vec_zlib_with_limit(data, max).map_err(|e| match e.status {
        TINFLStatus::HasMoreOutput => WireError::TooLarge,
        _ => WireError::Decompress,
    })
}

/// Compresses `data` as zlib. For building test payloads.
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 1)
}

/// Compresses `data` into a zstd frame at the fastest level. Mainly for
/// building test payloads.
pub fn zstd_compress(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let data: Vec<u8> = (0..=255).cycle().take(10_000).collect();
        let packed = zstd_compress(&data);
        assert_eq!(zstd_decompress(&packed, 20_000).unwrap(), data);
    }

    #[test]
    fn zlib_round_trip_and_limits() {
        let data: Vec<u8> = (0..=255).cycle().take(10_000).collect();
        let packed = zlib_compress(&data);
        assert_eq!(zlib_decompress(&packed, 10_000).unwrap(), data);
        assert_eq!(zlib_decompress(&packed, 9_999), Err(WireError::TooLarge));
        assert_eq!(
            zlib_decompress(&packed[..10], 20_000),
            Err(WireError::Decompress)
        );
        assert_eq!(
            zlib_decompress(b"not zlib", 100),
            Err(WireError::Decompress)
        );
        assert_eq!(zlib_decompress(&[], 100), Err(WireError::Decompress));
    }

    #[test]
    fn empty_round_trip() {
        assert_eq!(
            zstd_decompress(&zstd_compress(&[]), 10).unwrap(),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn limit_is_inclusive() {
        let packed = zstd_compress(&[7; 100]);
        assert_eq!(zstd_decompress(&packed, 100).unwrap().len(), 100);
        assert_eq!(zstd_decompress(&packed, 99), Err(WireError::TooLarge));
    }

    #[test]
    fn a_bomb_is_stopped() {
        let packed = zstd_compress(&vec![0; 5_000_000]);
        assert!(packed.len() < 5_000_000 / 10, "test input should compress");
        assert_eq!(zstd_decompress(&packed, 1_000), Err(WireError::TooLarge));
    }

    #[test]
    fn garbage_and_truncation_are_errors() {
        assert_eq!(zstd_decompress(b"", 10), Err(WireError::Decompress));
        assert_eq!(zstd_decompress(b"not zstd", 10), Err(WireError::Decompress));
        let packed = zstd_compress(&[1; 5000]);
        for cut in [4, 8, packed.len() - 1] {
            assert!(zstd_decompress(&packed[..cut], 10_000).is_err(), "{cut}");
        }
    }
}
