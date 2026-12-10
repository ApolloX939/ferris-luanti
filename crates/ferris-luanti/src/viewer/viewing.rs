//! The viewer's end of the link.

use std::io::{self, BufReader};
use std::net::{TcpStream, ToSocketAddrs};

use super::link::{Hello, ToBot, ToViewer, VERSION};

/// What a bot sends.
#[derive(Debug)]
pub struct Incoming {
    from: BufReader<TcpStream>,
}

impl Incoming {
    /// Waits for the next frame. An error means the link is over.
    pub fn next_frame(&mut self) -> io::Result<ToViewer> {
        ToViewer::read(&mut self.from)
    }

    /// Tells the bot something.
    pub fn ask(&mut self, request: &ToBot) -> io::Result<()> {
        request.write(self.from.get_mut())
    }

    /// The socket, so that another thread can shut the link down.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.from.get_ref().try_clone()
    }
}

/// Connects to a bot that accepts viewers. A wrong token is told by the
/// first frame, [`ToViewer::Refused`].
pub fn connect(address: impl ToSocketAddrs, token: &str) -> io::Result<Incoming> {
    let mut stream = TcpStream::connect(address)?;
    Hello {
        version: VERSION,
        token: token.into(),
    }
    .write(&mut stream)?;
    Ok(Incoming {
        from: BufReader::new(stream),
    })
}
