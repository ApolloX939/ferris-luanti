//! Keeping the link between a bot and a viewer from being read or changed on
//! the way (`Noise_NNpsk0`, keyed from the token).
//!
//! The viewer [`greet`]s, the bot [`answer`]s, and both then have [`Keys`]
//! that wrap the two directions of their connection. A bot should not count a
//! viewer as let in before it has read something sealed from it: a greeting
//! alone may be one heard earlier and sent again.

use std::io::{self, Read, Write};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};

use super::link::VERSION;

/// What a greeting starts with.
const MAGIC: &[u8; 3] = b"FLV";
const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
/// The longest handshake message taken.
const MAX_SHAKE: usize = 1024;
/// What the cipher adds to each piece.
const TAG: usize = 16;
/// The most that is sealed in one piece: Noise takes 65535 bytes with the tag.
const PIECE: usize = 65535 - TAG;

const LET_IN: u8 = 0;
const REFUSED: u8 = 1;

/// A viewer's greeting, waiting for its answer.
pub struct Greeting(Box<HandshakeState>);

/// The keys of a link that both ends have greeted on.
pub struct Keys(StatelessTransportState);

/// Opens what the other end sealed.
pub struct SealedRead<R> {
    from: R,
    keys: Arc<StatelessTransportState>,
    pieces: u64,
    /// The last piece, opened, and how much of it has been taken.
    open: Vec<u8>,
    taken: usize,
}

/// Seals what is written, for the other end to open.
pub struct SealedWrite<W> {
    to: W,
    keys: Arc<StatelessTransportState>,
    pieces: u64,
}

fn failed(error: snow::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn shake(token: &str, viewer: bool) -> io::Result<HandshakeState> {
    let key: [u8; 32] = Sha256::new()
        .chain_update(b"ferris-luanti viewer link\0")
        .chain_update(token)
        .finalize()
        .into();
    let builder = Builder::new(PATTERN.parse().map_err(failed)?)
        .psk(0, &key)
        .map_err(failed)?;
    if viewer {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .map_err(failed)
}

/// Writes a part of the greeting: its length and itself.
fn write_part(to: &mut impl Write, head: &[u8], part: &[u8]) -> io::Result<()> {
    let length = u16::try_from(part.len()).map_err(io::Error::other)?;
    to.write_all(&[head, &length.to_be_bytes(), part].concat())
}

fn read_part(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 2];
    from.read_exact(&mut length)?;
    let length = usize::from(u16::from_be_bytes(length));
    if length > MAX_SHAKE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut part = vec![0; length];
    from.read_exact(&mut part)?;
    Ok(part)
}

/// Writes a viewer's greeting.
pub fn greet(to: &mut impl Write, token: &str) -> io::Result<Greeting> {
    let mut shake = shake(token, true)?;
    let mut message = [0; MAX_SHAKE];
    let length = shake.write_message(&[], &mut message).map_err(failed)?;
    let head = [&MAGIC[..], &VERSION.to_be_bytes()].concat();
    write_part(to, &head, &message[..length])?;
    Ok(Greeting(Box::new(shake)))
}

impl Greeting {
    /// Reads the bot's answer: the keys, or why it will not have the viewer.
    pub fn finish(mut self, from: &mut impl Read) -> io::Result<Result<Keys, String>> {
        let mut kind = [0];
        from.read_exact(&mut kind)?;
        let part = read_part(from)?;
        if kind[0] != LET_IN {
            return Ok(Err(String::from_utf8_lossy(&part).into_owned()));
        }
        self.0
            .read_message(&part, &mut [0; MAX_SHAKE])
            .map_err(failed)?;
        let keys = self.0.into_stateless_transport_mode().map_err(failed)?;
        Ok(Ok(Keys(keys)))
    }
}

/// Reads a viewer's greeting and answers it. `None` if the viewer was
/// refused, which it has been told.
pub fn answer(from: &mut impl Read, to: &mut impl Write, token: &str) -> io::Result<Option<Keys>> {
    let mut head = [0; 5];
    from.read_exact(&mut head)?;
    let mut refuse = |why: &str| {
        write_part(to, &[REFUSED], why.as_bytes())?;
        Ok(None)
    };
    if head[..3] != MAGIC[..] || head[3..] != VERSION.to_be_bytes() {
        return refuse("the viewer and the bot are of different versions");
    }
    let hello = read_part(from)?;
    let mut shake = shake(token, false)?;
    // only one who has the token can have written it
    if shake.read_message(&hello, &mut [0; MAX_SHAKE]).is_err() {
        return refuse("wrong token");
    }
    let mut message = [0; MAX_SHAKE];
    let length = shake.write_message(&[], &mut message).map_err(failed)?;
    write_part(to, &[LET_IN], &message[..length])?;
    let keys = shake.into_stateless_transport_mode().map_err(failed)?;
    Ok(Some(Keys(keys)))
}

impl Keys {
    /// Wraps the two directions of the connection. Both ends count the pieces
    /// they seal, so this is done once.
    pub fn split<R, W>(self, from: R, to: W) -> (SealedRead<R>, SealedWrite<W>) {
        let keys = Arc::new(self.0);
        let read = SealedRead {
            from,
            keys: keys.clone(),
            pieces: 0,
            open: Vec::new(),
            taken: 0,
        };
        let write = SealedWrite {
            to,
            keys,
            pieces: 0,
        };
        (read, write)
    }
}

impl<R: Read> SealedRead<R> {
    /// Opens the next piece; `false` at the end.
    fn open_next(&mut self) -> io::Result<bool> {
        let mut length = [0; 2];
        // the end may come between pieces, but not within one
        if self.from.read(&mut length[..1])? == 0 {
            return Ok(false);
        }
        self.from.read_exact(&mut length[1..])?;
        let mut sealed = vec![0; usize::from(u16::from_be_bytes(length))];
        self.from.read_exact(&mut sealed)?;
        self.open.resize(sealed.len(), 0);
        let opened = self
            .keys
            .read_message(self.pieces, &sealed, &mut self.open)
            .map_err(failed)?;
        self.open.truncate(opened);
        self.pieces += 1;
        self.taken = 0;
        Ok(true)
    }

    /// What is read from.
    pub fn get_ref(&self) -> &R {
        &self.from
    }
}

impl<R: Read> Read for SealedRead<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.taken == self.open.len() {
            if !self.open_next()? {
                return Ok(0);
            }
        }
        let mut rest = &self.open[self.taken..];
        let count = rest.read(into)?;
        self.taken += count;
        Ok(count)
    }
}

impl<W> SealedWrite<W> {
    /// What is written to.
    pub fn get_ref(&self) -> &W {
        &self.to
    }

    /// What is written to.
    pub fn into_inner(self) -> W {
        self.to
    }
}

impl<W: Write> Write for SealedWrite<W> {
    fn write(&mut self, said: &[u8]) -> io::Result<usize> {
        let piece = &said[..said.len().min(PIECE)];
        let mut sealed = vec![0; 2 + piece.len() + TAG];
        let length = self
            .keys
            .write_message(self.pieces, piece, &mut sealed[2..])
            .map_err(failed)?;
        let said_length = u16::try_from(length).map_err(io::Error::other)?;
        sealed[..2].copy_from_slice(&said_length.to_be_bytes());
        self.to.write_all(&sealed[..2 + length])?;
        self.pieces += 1;
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    /// The two ends after a greeting with these tokens, writing into vectors,
    /// or what the viewer was told.
    fn greeted(viewers: &str, bots: &str) -> Result<(Keys, Keys), String> {
        let mut hello = Vec::new();
        let greeting = greet(&mut hello, viewers).unwrap();
        let mut reply = Vec::new();
        let bot = answer(&mut hello.as_slice(), &mut reply, bots).unwrap();
        let viewer = greeting.finish(&mut reply.as_slice()).unwrap()?;
        Ok((viewer, bot.unwrap()))
    }

    fn sealed(keys: Keys, said: &[u8]) -> Vec<u8> {
        let (_, mut to) = keys.split(std::io::empty(), Vec::new());
        to.write_all(said).unwrap();
        to.into_inner()
    }

    fn opened(keys: Keys, wire: &[u8]) -> std::io::Result<Vec<u8>> {
        let (mut from, _) = keys.split(wire, std::io::sink());
        let mut out = Vec::new();
        from.read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn what_one_end_says_the_other_hears_and_nobody_between() {
        let (viewer, bot) = greeted("secret", "secret").unwrap();
        let wire = sealed(viewer, b"attack at dawn");
        assert!(!wire.windows(6).any(|part| part == b"attack"));
        assert_eq!(opened(bot, &wire).unwrap(), b"attack at dawn");
    }

    #[test]
    fn much_is_said_in_pieces() {
        let long: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        let (viewer, bot) = greeted("secret", "secret").unwrap();
        let wire = sealed(bot, &long);
        assert_eq!(opened(viewer, &wire).unwrap(), long);
    }

    #[test]
    fn a_wrong_token_is_told_so() {
        let why = greeted("guess", "secret").map(|_| ()).unwrap_err();
        assert_eq!(why, "wrong token");
    }

    #[test]
    fn what_is_changed_or_cut_on_the_way_is_not_taken() {
        let (viewer, bot) = greeted("secret", "secret").unwrap();
        let mut wire = sealed(viewer, b"walk north");
        wire[5] ^= 1;
        assert!(opened(bot, &wire).is_err());
        let (viewer, bot) = greeted("secret", "secret").unwrap();
        let wire = sealed(viewer, b"walk north");
        assert!(opened(bot, &wire[..wire.len() - 1]).is_err());
    }

    #[test]
    fn one_of_another_version_or_that_says_something_else_is_refused() {
        let mut hello = Vec::new();
        greet(&mut hello, "secret").unwrap();
        hello[4] ^= 1;
        for said in [hello.as_slice(), &[0, 0, 0, 5, 0, b'{', b'}', 0]] {
            let mut reply = Vec::new();
            let let_in = answer(&mut &*said, &mut reply, "secret").unwrap();
            assert!(let_in.is_none());
            assert!(!reply.is_empty());
        }
    }
}
