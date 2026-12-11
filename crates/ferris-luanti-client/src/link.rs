//! The link to a bot, read on a thread of its own so that the window never
//! waits for it.

use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use eframe::egui::Context;
use ferris_luanti::media_cache::DirMediaCache;
use ferris_luanti::viewer::link::ToViewer;
use ferris_luanti::viewer::{Asker, Incoming, connect};

use crate::media::Pictures;

/// What the thread passes on.
#[derive(Debug)]
pub(crate) enum Heard {
    /// The bot can be told things now, through this.
    Open(Asker),
    /// The bot sent this.
    Frame(ToViewer),
    /// Where the fetching of textures and models stands; `None` if the bot
    /// has none to give.
    Media(Option<Pictures>),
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
    /// Starts connecting, to keep the media files in `folder`. `ctx` is told
    /// to repaint when there is news.
    pub(crate) fn new(address: String, token: String, folder: PathBuf, ctx: Context) -> Self {
        let (to, heard) = channel();
        let socket = Arc::new(Mutex::new(Socket::default()));
        let theirs = socket.clone();
        thread::spawn(move || read(&address, &token, &folder, &theirs, &to, &ctx));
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

fn read(
    address: &str,
    token: &str,
    folder: &Path,
    socket: &Mutex<Socket>,
    to: &Sender<Heard>,
    ctx: &Context,
) {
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
    let mut pictures = None;
    let mut open = false;
    while let Ok(frame) = incoming.next_frame() {
        if !open && let Ok(asker) = incoming.asker() {
            open = true;
            if !tell(Heard::Open(asker)) {
                return;
            }
        }
        let heard = match frame {
            ToViewer::Media(None) => Heard::Media(None),
            ToViewer::Media(Some(listed)) => match fetch(&mut incoming, folder, listed) {
                Ok(fetching) => Heard::Media(Some(pictures.insert(fetching).clone())),
                Err(why) => {
                    tell(Heard::Over(why));
                    return;
                }
            },
            ToViewer::File { sha1, data } => {
                let Some(pictures) = &mut pictures else {
                    continue;
                };
                if !pictures.keep(sha1, &data) {
                    continue;
                }
                Heard::Media(Some(pictures.clone()))
            }
            frame => Heard::Frame(frame),
        };
        if !tell(heard) {
            return;
        }
    }
    tell(Heard::Over("Lost the link to the bot".into()));
}

/// Asks the bot for the files that are not in the folder yet.
fn fetch(
    incoming: &mut Incoming,
    folder: &Path,
    listed: Vec<(String, [u8; 20])>,
) -> Result<Pictures, String> {
    let cache = DirMediaCache::new(folder)
        .map_err(|e| format!("Cannot keep media in {}: {e}", folder.display()))?;
    let pictures = Pictures::new(cache, listed);
    for request in pictures.requests() {
        incoming
            .ask(&request)
            .map_err(|_| "Lost the link to the bot".to_string())?;
    }
    Ok(pictures)
}
