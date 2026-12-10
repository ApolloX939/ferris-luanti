//! The viewer's end of the link.

use std::io::{self, BufReader};
use std::net::{TcpStream, ToSocketAddrs};

use super::link::{Hello, ToBot, ToViewer, VERSION};
use super::seal::{self, Greeting, SealedRead, SealedWrite};

/// What a bot sends.
pub struct Incoming {
    socket: TcpStream,
    state: State,
}

/// How far the link has got.
enum State {
    /// The bot has been greeted and has not answered.
    Greeting(Greeting),
    Open(SealedRead<BufReader<TcpStream>>, SealedWrite<TcpStream>),
    /// The bot would not have this viewer, or the greeting failed.
    Over,
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // not its keys
        f.debug_struct("Incoming")
            .field("socket", &self.socket)
            .finish_non_exhaustive()
    }
}

impl Incoming {
    /// Waits for the next frame. An error means the link is over.
    pub fn next_frame(&mut self) -> io::Result<ToViewer> {
        if let State::Open(from, _) = &mut self.state {
            return ToViewer::read(from);
        }
        let State::Greeting(greeting) = std::mem::replace(&mut self.state, State::Over) else {
            return Err(io::ErrorKind::NotConnected.into());
        };
        let keys = match greeting.finish(&mut self.socket)? {
            Ok(keys) => keys,
            Err(why) => return Ok(ToViewer::Refused(why)),
        };
        let from = BufReader::new(self.socket.try_clone()?);
        let (from, mut to) = keys.split(from, self.socket.try_clone()?);
        // the first thing sealed shows the bot that this is no old greeting
        // sent again
        Hello { version: VERSION }.write(&mut to)?;
        self.state = State::Open(from, to);
        self.next_frame()
    }

    /// Tells the bot something. Only once a frame has come from it.
    pub fn ask(&mut self, request: &ToBot) -> io::Result<()> {
        match &mut self.state {
            State::Open(_, to) => request.write(to),
            State::Greeting(_) | State::Over => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    /// The socket, so that another thread can shut the link down.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.socket.try_clone()
    }
}

/// Connects to a bot that accepts viewers. The link is encrypted with keys
/// made from the token. A wrong token is told by the first frame,
/// [`ToViewer::Refused`].
pub fn connect(address: impl ToSocketAddrs, token: &str) -> io::Result<Incoming> {
    let mut socket = TcpStream::connect(address)?;
    let greeting = seal::greet(&mut socket, token)?;
    Ok(Incoming {
        socket,
        state: State::Greeting(greeting),
    })
}
