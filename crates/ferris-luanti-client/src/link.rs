//! The link to a bot, read on a thread of its own so that the window never
//! waits for it.

use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use eframe::egui::Context;
use ferris_luanti::viewer::connect;
use ferris_luanti::viewer::link::ToViewer;

/// What the thread passes on.
#[derive(Debug)]
pub(crate) enum Heard {
    /// The bot sent this.
    Frame(ToViewer),
    /// The link is over, or was never made; this says why.
    Over(String),
}

#[derive(Debug, Default)]
struct Socket {
    stream: Option<TcpStream>,
    /// The window is done with the link.
    dropped: bool,
}

/// One link. Dropping it closes it.
#[derive(Debug)]
pub(crate) struct Link {
    pub(crate) heard: Receiver<Heard>,
    socket: Arc<Mutex<Socket>>,
}

fn locked(socket: &Mutex<Socket>) -> MutexGuard<'_, Socket> {
    socket.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Link {
    /// Starts connecting. `ctx` is told to repaint when there is news.
    pub(crate) fn new(address: String, token: String, ctx: Context) -> Self {
        let (to, heard) = channel();
        let socket = Arc::new(Mutex::new(Socket::default()));
        let theirs = socket.clone();
        thread::spawn(move || read(&address, &token, &theirs, &to, &ctx));
        Self { heard, socket }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let mut socket = locked(&self.socket);
        socket.dropped = true;
        if let Some(stream) = &socket.stream {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn read(address: &str, token: &str, socket: &Mutex<Socket>, to: &Sender<Heard>, ctx: &Context) {
    let tell = |heard| {
        let there = to.send(heard).is_ok();
        ctx.request_repaint();
        there
    };
    let incoming = connect(address, token).and_then(|incoming| {
        let stream = incoming.socket()?;
        Ok((incoming, stream))
    });
    let (mut incoming, stream) = match incoming {
        Ok(connected) => connected,
        Err(error) => {
            tell(Heard::Over(format!("Could not connect: {error}")));
            return;
        }
    };
    {
        let mut socket = locked(socket);
        if socket.dropped {
            return;
        }
        socket.stream = Some(stream);
    }
    while let Ok(frame) = incoming.next_frame() {
        if !tell(Heard::Frame(frame)) {
            return;
        }
    }
    tell(Heard::Over("Lost the link to the bot".into()));
}
