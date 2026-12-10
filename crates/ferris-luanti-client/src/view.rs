//! Building what is seen of the world, on a thread of its own: it takes a
//! while, and the window is not to wait for it.
//!
//! The thread keeps its own copy of the bot's state, fed what the window's is
//! fed, so that neither waits for the other.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::Context;
use ferris_luanti::media_cache::MediaCache;
use ferris_luanti::proto::message::ToClient;
use ferris_luanti::proto::wire::V3f;
use ferris_luanti::screenshot::{self, Light, Scene, View};
use ferris_luanti::session::{Event, Mirror, SessionError};
use ferris_luanti::viewer::link::ToViewer;

use crate::media::Pictures;

/// How often the world is built again at most.
pub(crate) const REDRAW: Duration = Duration::from_millis(200);

/// Takes in a frame that changes the state, and says what happened. `None`
/// for a frame that is about something else.
pub(crate) fn follow(
    copy: &mut Mirror,
    frame: &ToViewer,
    now: Duration,
) -> Option<Result<Vec<Event>, SessionError>> {
    match frame {
        ToViewer::Message(bytes) => Some(match ToClient::decode(bytes) {
            Ok(message) => copy.apply(message, now),
            Err(error) => Err(error.into()),
        }),
        ToViewer::Payload(bytes) => Some(copy.apply_payload(bytes, now)),
        &ToViewer::Player {
            position: [x, y, z],
            pitch,
            yaw,
            wield_index,
        } => {
            copy.place(V3f { x, y, z }, pitch, yaw, wield_index);
            Some(Ok(Vec::new()))
        }
        _ => None,
    }
}

/// What the thread is told.
enum News {
    Frame(ToViewer),
    Pictures(Option<Pictures>),
}

/// A scene, and what its textures are made from.
#[derive(Debug)]
pub(crate) struct Built {
    pub(crate) scene: Scene,
    pub(crate) pictures: Pictures,
}

/// The thread that builds the scenes of one copy. Dropping it ends it.
#[derive(Debug)]
pub(crate) struct Builder {
    news: Sender<News>,
    built: Receiver<Built>,
}

impl Builder {
    /// Starts one on `copy`, whose times are counted from `started`. `ctx` is
    /// told to repaint when there is a scene.
    pub(crate) fn new(copy: Mirror, started: Instant, ctx: Context) -> Self {
        let (news, heard) = channel();
        let (to, built) = channel();
        thread::spawn(move || build(copy, started, &heard, &to, &ctx));
        Self { news, built }
    }

    pub(crate) fn hear(&self, frame: &ToViewer) {
        // the thread is gone only if it panicked: then nothing more is drawn
        let _ = self.news.send(News::Frame(frame.clone()));
    }

    pub(crate) fn take_pictures(&self, pictures: Option<&Pictures>) {
        let _ = self.news.send(News::Pictures(pictures.cloned()));
    }

    /// The latest scene since the last call, if there is one.
    pub(crate) fn latest(&self) -> Option<Built> {
        self.built.try_iter().last()
    }
}

fn build(
    mut copy: Mirror,
    started: Instant,
    news: &Receiver<News>,
    to: &Sender<Built>,
    ctx: &Context,
) {
    let mut pictures: Option<Pictures> = None;
    let mut changed = false;
    let mut last: Option<Instant> = None;
    loop {
        // everything it is drawn with has to be here
        let ready = changed
            && pictures.as_ref().is_some_and(|pictures| {
                let (here, all) = pictures.count();
                here == all
            });
        let first = if ready {
            let rest = last.map_or(Duration::ZERO, |at| REDRAW.saturating_sub(at.elapsed()));
            news.recv_timeout(rest)
        } else {
            news.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match first {
            // with whatever else has come meanwhile
            Ok(first) => {
                for news in std::iter::once(first).chain(news.try_iter()) {
                    match news {
                        News::Frame(frame) => {
                            // the window's copy says what is wrong with it
                            let _ = follow(&mut copy, &frame, started.elapsed());
                        }
                        News::Pictures(new) => pictures = new,
                    }
                    changed = true;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let due = last.is_none_or(|at| at.elapsed() >= REDRAW);
        let Some(pictures) = pictures.as_ref().filter(|pictures| {
            let (here, all) = pictures.count();
            changed && due && here == all
        }) else {
            continue;
        };
        changed = false;
        let mut media = |name: &str| pictures.cache.get(pictures.files.get(name)?);
        let scene = screenshot::scene(
            copy.session(),
            started.elapsed(),
            &mut media,
            View::FirstPerson,
            Light::Server,
        );
        // it fails until the bot is placed and the definitions have come
        let Ok(scene) = scene else {
            continue;
        };
        last = Some(Instant::now());
        let built = Built {
            scene,
            pictures: pictures.clone(),
        };
        if to.send(built).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}
