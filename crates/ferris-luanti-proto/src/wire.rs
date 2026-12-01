//! Primitive readers and writers for Luanti's payload encoding.
//!
//! Verified against Luanti 5.18.0 (`src/util/serialize.h`,
//! `src/network/networkpacket.cpp`):
//!
//! - integers are big-endian,
//! - strings are a big-endian `u16` byte length followed by the bytes, with no
//!   terminator and a maximum of [`STRING_MAX_LEN`],
//! - booleans are one byte, where any non-zero value is true,
//! - `f1000` is an `i32` holding the value times 1000,
//! - `f32` is read and written as raw IEEE-754 bits. Luanti selects between a
//!   raw-bits mode and a software conversion at run time; the software mode
//!   is assumed to produce the same bits (not verified).

use std::fmt;

/// Maximum length of a string on the wire (`STRING_MAX_LEN`, verified).
pub const STRING_MAX_LEN: usize = 0xFFFF;

/// Maximum length of a long (`u32` length) string (`LONG_STRING_MAX_LEN` in
/// `networkpacket.h`, verified).
pub const LONG_STRING_MAX_LEN: usize = 64 * 1024 * 1024;

/// Scale factor of the `f1000` fixed-point type (`FIXEDPOINT_FACTOR`,
/// verified).
pub const FIXEDPOINT_FACTOR: f32 = 1000.0;

/// Errors from reading or writing payload primitives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WireError {
    /// The input ended before the value was complete.
    Truncated,
    /// A string was longer than [`STRING_MAX_LEN`].
    StringTooLong,
    /// A list had more entries than its length field can hold.
    TooMany,
    /// A compressed block was not valid zstd data.
    Decompress,
    /// A compressed block would expand past the allowed size.
    TooLarge,
    /// A versioned structure has a version Luanti's client also rejects.
    UnsupportedVersion,
    /// A value Luanti's client rejects as invalid.
    Invalid,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "payload truncated"),
            Self::StringTooLong => write!(f, "string too long for the wire format"),
            Self::TooMany => write!(f, "too many entries for the wire format"),
            Self::Decompress => write!(f, "invalid compressed data"),
            Self::TooLarge => write!(f, "decompressed data exceeds the size limit"),
            Self::UnsupportedVersion => write!(f, "unsupported structure version"),
            Self::Invalid => write!(f, "invalid value"),
        }
    }
}

impl std::error::Error for WireError {}

/// Reads primitives from a byte slice, front to back.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Creates a reader over `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    /// Bytes not yet read.
    pub fn remaining(&self) -> usize {
        self.data.len()
    }

    /// Takes the next `n` bytes.
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.data.len() < n {
            return Err(WireError::Truncated);
        }
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        Ok(head)
    }

    /// The remaining bytes, without taking them.
    pub fn peek_rest(&self) -> &'a [u8] {
        self.data
    }

    /// Takes all remaining bytes.
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.data)
    }

    /// Reads a `u8`.
    pub fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }

    /// Reads a big-endian `u16`.
    pub fn u16(&mut self) -> Result<u16, WireError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    /// Reads a big-endian `u32`.
    pub fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Reads a big-endian `u64`.
    pub fn u64(&mut self) -> Result<u64, WireError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_be_bytes(a))
    }

    /// Reads a big-endian `i32`.
    pub fn i32(&mut self) -> Result<i32, WireError> {
        Ok(self.u32()? as i32)
    }

    /// Reads an `f32` as raw big-endian IEEE-754 bits.
    pub fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// Reads an `f1000` fixed-point value.
    pub fn f1000(&mut self) -> Result<f32, WireError> {
        Ok(self.i32()? as f32 / FIXEDPOINT_FACTOR)
    }

    /// Reads a boolean byte (any non-zero value is true).
    pub fn bool(&mut self) -> Result<bool, WireError> {
        Ok(self.u8()? != 0)
    }

    /// Reads a `u16`-length-prefixed string as raw bytes.
    pub fn string(&mut self) -> Result<&'a [u8], WireError> {
        let len = usize::from(self.u16()?);
        self.take(len)
    }

    /// Reads a `u32`-length-prefixed string as raw bytes
    /// (`readLongString`). A length over [`LONG_STRING_MAX_LEN`] is rejected
    /// as Luanti does.
    pub fn long_string(&mut self) -> Result<&'a [u8], WireError> {
        let len = self.u32()? as usize;
        if len > LONG_STRING_MAX_LEN {
            return Err(WireError::StringTooLong);
        }
        self.take(len)
    }
}

/// Builds a payload by appending primitives.
#[derive(Debug, Clone, Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// Creates an empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Finishes and returns the bytes written.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Writes a `u8`.
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    /// Writes a big-endian `u16`.
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    /// Writes a big-endian `u32`.
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    /// Writes a big-endian `u64`.
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    /// Writes a boolean as one byte.
    pub fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    /// Writes a `u16`-length-prefixed string.
    pub fn string(&mut self, s: &[u8]) -> Result<(), WireError> {
        if s.len() > STRING_MAX_LEN {
            return Err(WireError::StringTooLong);
        }
        // length checked above, so the cast cannot truncate
        self.u16(s.len() as u16);
        self.buf.extend_from_slice(s);
        Ok(())
    }

    /// Appends raw bytes with no length prefix.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Writes a `u32`-length-prefixed string (`putLongString`).
    pub fn long_string(&mut self, s: &[u8]) -> Result<(), WireError> {
        if s.len() > LONG_STRING_MAX_LEN {
            return Err(WireError::StringTooLong);
        }
        // bounded by LONG_STRING_MAX_LEN, so it fits a u32
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Compound types
//
// Each is the plain concatenation of its parts (`NetworkPacket::operator<<` /
// `>>` in `networkpacket.cpp`, verified): floats are raw big-endian `f32`
// (not fixed-point), integers are big-endian, signed integers are the
// two's-complement of the unsigned ones.
// ---------------------------------------------------------------------------

/// Maximum length of a wide string, in UTF-16 code units
/// (`WIDE_STRING_MAX_LEN`, verified).
pub const WIDE_STRING_MAX_LEN: usize = 0xFFFF;

/// Two `f32`s (`v2f`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct V2f {
    /// X component.
    pub x: f32,
    /// Y component.
    pub y: f32,
}

/// Three `f32`s (`v3f`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct V3f {
    /// X component.
    pub x: f32,
    /// Y component.
    pub y: f32,
    /// Z component.
    pub z: f32,
}

/// Three `i16`s (`v3s16`), used for map block positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct V3s16 {
    /// X component.
    pub x: i16,
    /// Y component.
    pub y: i16,
    /// Z component.
    pub z: i16,
}

/// Two `i32`s (`v2s32`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct V2s32 {
    /// X component.
    pub x: i32,
    /// Y component.
    pub y: i32,
}

/// Three `i32`s (`v3s32`), used for node positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct V3s32 {
    /// X component.
    pub x: i32,
    /// Y component.
    pub y: i32,
    /// Z component.
    pub z: i32,
}

/// A color. On the wire it is one big-endian `u32` holding `0xAARRGGBB`
/// (`SColor`, `readARGB8`), so the bytes are alpha, red, green, blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Color {
    /// Alpha (255 is opaque).
    pub a: u8,
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Color {
    /// The `0xAARRGGBB` value.
    pub fn to_argb(self) -> u32 {
        u32::from_be_bytes([self.a, self.r, self.g, self.b])
    }

    /// Splits a `0xAARRGGBB` value.
    pub fn from_argb(argb: u32) -> Self {
        let [a, r, g, b] = argb.to_be_bytes();
        Self { a, r, g, b }
    }
}

impl Reader<'_> {
    /// Reads a `u16`-length-prefixed string as text. Invalid UTF-8 is
    /// replaced with U+FFFD, since Luanti treats these strings as bytes and
    /// a stray byte should not fail a join.
    pub fn text(&mut self) -> Result<String, WireError> {
        Ok(String::from_utf8_lossy(self.string()?).into_owned())
    }

    /// Reads an `i8`.
    pub fn i8(&mut self) -> Result<i8, WireError> {
        Ok(i8::from_be_bytes([self.u8()?]))
    }

    /// Reads an `i16`.
    pub fn i16(&mut self) -> Result<i16, WireError> {
        Ok(self.u16()? as i16)
    }

    /// Reads a [`V2f`].
    pub fn v2f(&mut self) -> Result<V2f, WireError> {
        Ok(V2f {
            x: self.f32()?,
            y: self.f32()?,
        })
    }

    /// Reads a [`V3f`].
    pub fn v3f(&mut self) -> Result<V3f, WireError> {
        Ok(V3f {
            x: self.f32()?,
            y: self.f32()?,
            z: self.f32()?,
        })
    }

    /// Reads a [`V3s16`].
    pub fn v3s16(&mut self) -> Result<V3s16, WireError> {
        Ok(V3s16 {
            x: self.i16()?,
            y: self.i16()?,
            z: self.i16()?,
        })
    }

    /// Reads a [`V2s32`].
    pub fn v2s32(&mut self) -> Result<V2s32, WireError> {
        Ok(V2s32 {
            x: self.i32()?,
            y: self.i32()?,
        })
    }

    /// Reads a [`V3s32`].
    pub fn v3s32(&mut self) -> Result<V3s32, WireError> {
        Ok(V3s32 {
            x: self.i32()?,
            y: self.i32()?,
            z: self.i32()?,
        })
    }

    /// Reads a [`Color`].
    pub fn color(&mut self) -> Result<Color, WireError> {
        Ok(Color::from_argb(self.u32()?))
    }

    /// Reads a wide string: a `u16` count of UTF-16 code units, then that
    /// many big-endian `u16`s (`operator>>(std::wstring&)`, verified).
    /// Unpaired surrogates become U+FFFD. The count is checked against the
    /// remaining input before anything is allocated.
    pub fn wide_string(&mut self) -> Result<String, WireError> {
        let units = usize::from(self.u16()?);
        let bytes = self.take(units * 2)?;
        let decoded = char::decode_utf16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair)),
        )
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER));
        Ok(decoded.collect())
    }
}

impl Writer {
    /// Writes an `i8`.
    pub fn i8(&mut self, v: i8) {
        self.u8(v.to_be_bytes()[0]);
    }

    /// Writes an `i16`.
    pub fn i16(&mut self, v: i16) {
        self.u16(v as u16);
    }

    /// Writes an `i32`.
    pub fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }

    /// Writes a raw big-endian `f32`.
    pub fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }

    /// Writes a [`V2f`].
    pub fn v2f(&mut self, v: V2f) {
        self.f32(v.x);
        self.f32(v.y);
    }

    /// Writes a [`V3f`].
    pub fn v3f(&mut self, v: V3f) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }

    /// Writes a [`V3s16`].
    pub fn v3s16(&mut self, v: V3s16) {
        self.i16(v.x);
        self.i16(v.y);
        self.i16(v.z);
    }

    /// Writes a [`V2s32`].
    pub fn v2s32(&mut self, v: V2s32) {
        self.i32(v.x);
        self.i32(v.y);
    }

    /// Writes a [`V3s32`].
    pub fn v3s32(&mut self, v: V3s32) {
        self.i32(v.x);
        self.i32(v.y);
        self.i32(v.z);
    }

    /// Writes a [`Color`].
    pub fn color(&mut self, c: Color) {
        self.u32(c.to_argb());
    }

    /// Writes a wide string as UTF-16, with the count in code units
    /// (characters outside the basic plane take two). Fails if it needs more
    /// than [`WIDE_STRING_MAX_LEN`] units.
    pub fn wide_string(&mut self, s: &str) -> Result<(), WireError> {
        let units: Vec<u16> = s.encode_utf16().collect();
        if units.len() > WIDE_STRING_MAX_LEN {
            return Err(WireError::StringTooLong);
        }
        // bounded by WIDE_STRING_MAX_LEN
        self.u16(units.len() as u16);
        for unit in units {
            self.u16(unit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_are_big_endian() {
        let mut r = Reader::new(&[
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
            0x0f,
        ]);
        assert_eq!(r.u8().unwrap(), 0x01);
        assert_eq!(r.u16().unwrap(), 0x0203);
        assert_eq!(r.u32().unwrap(), 0x0405_0607);
        assert_eq!(r.u64().unwrap(), 0x0809_0a0b_0c0d_0e0f);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn writer_matches_reader() {
        let mut w = Writer::new();
        w.u8(7);
        w.u16(0xabcd);
        w.u32(0xdead_beef);
        w.u64(0x0123_4567_89ab_cdef);
        w.bool(true);
        w.string(b"hi").unwrap();
        let bytes = w.into_bytes();
        assert_eq!(
            bytes,
            [
                7, // u8
                0xab, 0xcd, // u16
                0xde, 0xad, 0xbe, 0xef, // u32
                0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, // u64
                1,    // bool
                0, 2, b'h', b'i', // string
            ]
        );
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u8().unwrap(), 7);
        assert_eq!(r.u16().unwrap(), 0xabcd);
        assert_eq!(r.u32().unwrap(), 0xdead_beef);
        assert_eq!(r.u64().unwrap(), 0x0123_4567_89ab_cdef);
        assert!(r.bool().unwrap());
        assert_eq!(r.string().unwrap(), b"hi");
    }

    #[test]
    fn strings_have_u16_length_prefix() {
        let mut r = Reader::new(&[0, 3, b'a', b'b', b'c', 9]);
        assert_eq!(r.string().unwrap(), b"abc");
        assert_eq!(r.u8().unwrap(), 9);
    }

    #[test]
    fn string_length_beyond_input_is_truncated() {
        assert_eq!(
            Reader::new(&[0, 5, 1, 2]).string(),
            Err(WireError::Truncated)
        );
        assert_eq!(Reader::new(&[0]).string(), Err(WireError::Truncated));
    }

    #[test]
    fn string_too_long_is_rejected() {
        let long = vec![0u8; STRING_MAX_LEN + 1];
        assert_eq!(Writer::new().string(&long), Err(WireError::StringTooLong));
        assert!(Writer::new().string(&long[..STRING_MAX_LEN]).is_ok());
    }

    #[test]
    fn bool_nonzero_is_true() {
        let mut r = Reader::new(&[0, 1, 2, 255]);
        assert!(!r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert!(r.bool().unwrap());
    }

    #[test]
    fn f1000_is_scaled_i32() {
        let mut r = Reader::new(&[0, 0, 0, 90, 0xff, 0xff, 0xfc, 0x18]);
        assert!((r.f1000().unwrap() - 0.09).abs() < 1e-6);
        assert!((r.f1000().unwrap() + 1.0).abs() < 1e-6);
    }

    #[test]
    fn f32_is_ieee_bits() {
        let mut r = Reader::new(&[0x3f, 0x80, 0x00, 0x00]);
        assert_eq!(r.f32().unwrap(), 1.0);
    }

    #[test]
    fn short_reads_are_truncated() {
        assert_eq!(Reader::new(&[]).u8(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[1]).u16(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[1, 2, 3]).u32(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[0; 7]).u64(), Err(WireError::Truncated));
    }

    // ---- compound types ---------------------------------------------------

    use crate::testutil::Rng;

    #[test]
    fn compound_known_vectors() {
        let mut w = Writer::new();
        w.v3f(V3f {
            x: 1.0,
            y: -2.0,
            z: 0.5,
        });
        w.v3s16(V3s16 {
            x: -1,
            y: 2,
            z: -32768,
        });
        w.color(Color {
            a: 0xAA,
            r: 0x11,
            g: 0x22,
            b: 0x33,
        });
        assert_eq!(
            w.into_bytes(),
            [
                0x3f, 0x80, 0, 0, 0xc0, 0, 0, 0, 0x3f, 0, 0, 0, // 1.0, -2.0, 0.5
                0xff, 0xff, 0, 2, 0x80, 0, // -1, 2, -32768
                0xaa, 0x11, 0x22, 0x33, // ARGB
            ]
        );
    }

    #[test]
    fn signed_integers_are_twos_complement() {
        let mut r = Reader::new(&[0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0x80]);
        assert_eq!(r.i8().unwrap(), -1);
        assert_eq!(r.i16().unwrap(), -2);
        assert_eq!(r.i32().unwrap(), -2);
        assert_eq!(r.i8().unwrap(), -128);
    }

    #[test]
    fn wide_strings_use_utf16_code_units() {
        let mut w = Writer::new();
        w.wide_string("aé😀").unwrap();
        // 'a', 'é', then U+1F600 as the surrogate pair D83D DE00: 4 units
        assert_eq!(
            w.into_bytes(),
            [0, 4, 0, 0x61, 0, 0xe9, 0xd8, 0x3d, 0xde, 0x00]
        );
        let mut r = Reader::new(&[0, 4, 0, 0x61, 0, 0xe9, 0xd8, 0x3d, 0xde, 0x00]);
        assert_eq!(r.wide_string().unwrap(), "aé😀");
        // an unpaired high surrogate is replaced, not an error
        let mut r = Reader::new(&[0, 2, 0xd8, 0x3d, 0, 0x62]);
        assert_eq!(r.wide_string().unwrap(), "\u{fffd}b");
        let mut r = Reader::new(&[0, 0]);
        assert_eq!(r.wide_string().unwrap(), "");
    }

    #[test]
    fn wide_string_length_is_checked_before_allocating() {
        // claims 65535 units but carries one
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0, 0x61]).wide_string(),
            Err(WireError::Truncated)
        );
        let long = "x".repeat(WIDE_STRING_MAX_LEN + 1);
        assert_eq!(
            Writer::new().wide_string(&long),
            Err(WireError::StringTooLong)
        );
        // exactly the maximum is fine, and a pair counts as two
        assert!(
            Writer::new()
                .wide_string(&"x".repeat(WIDE_STRING_MAX_LEN))
                .is_ok()
        );
        assert_eq!(
            Writer::new().wide_string(&"😀".repeat(WIDE_STRING_MAX_LEN / 2 + 1)),
            Err(WireError::StringTooLong)
        );
    }

    #[test]
    fn compound_reads_fail_cleanly_when_truncated() {
        let mut w = Writer::new();
        w.v3f(V3f::default());
        let bytes = w.into_bytes();
        for cut in 0..bytes.len() {
            assert_eq!(Reader::new(&bytes[..cut]).v3f(), Err(WireError::Truncated));
        }
        assert_eq!(Reader::new(&[0; 5]).v3s16(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[0; 7]).v2s32(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[0; 3]).color(), Err(WireError::Truncated));
    }

    #[test]
    fn random_values_round_trip() {
        let mut rng = Rng::new(0x1234_5678_9abc_def1);
        for _ in 0..2000 {
            let f = rng.finite_f32();
            let v2 = V2f {
                x: rng.finite_f32(),
                y: rng.finite_f32(),
            };
            let v3 = V3f {
                x: rng.finite_f32(),
                y: rng.finite_f32(),
                z: rng.finite_f32(),
            };
            let s16 = V3s16 {
                x: rng.next() as i16,
                y: rng.next() as i16,
                z: rng.next() as i16,
            };
            let s32 = V3s32 {
                x: rng.next() as i32,
                y: rng.next() as i32,
                z: rng.next() as i32,
            };
            let p = V2s32 {
                x: rng.next() as i32,
                y: rng.next() as i32,
            };
            let color = Color::from_argb(rng.next() as u32);
            let text = rng.string(40);
            let (i8v, i16v, i32v) = (rng.next() as i8, rng.next() as i16, rng.next() as i32);

            let mut w = Writer::new();
            w.f32(f);
            w.v2f(v2);
            w.v3f(v3);
            w.v3s16(s16);
            w.v3s32(s32);
            w.v2s32(p);
            w.color(color);
            w.wide_string(&text).unwrap();
            w.i8(i8v);
            w.i16(i16v);
            w.i32(i32v);
            let bytes = w.into_bytes();

            let mut r = Reader::new(&bytes);
            assert_eq!(r.f32().unwrap(), f);
            assert_eq!(r.v2f().unwrap(), v2);
            assert_eq!(r.v3f().unwrap(), v3);
            assert_eq!(r.v3s16().unwrap(), s16);
            assert_eq!(r.v3s32().unwrap(), s32);
            assert_eq!(r.v2s32().unwrap(), p);
            assert_eq!(r.color().unwrap(), color);
            assert_eq!(r.wide_string().unwrap(), text);
            assert_eq!(r.i8().unwrap(), i8v);
            assert_eq!(r.i16().unwrap(), i16v);
            assert_eq!(r.i32().unwrap(), i32v);
            assert_eq!(r.remaining(), 0);
        }
    }
}
