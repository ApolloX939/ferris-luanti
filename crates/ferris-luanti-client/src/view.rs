//! Building what is seen of the world, on a thread of its own: it takes a
//! while, and the window is not to wait for it.
//!
//! The thread keeps its own copy of the bot's state, fed what the window's is
//! fed, so that neither waits for the other.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::edits::Edits;
use crate::forms::Laid;
use crate::items::Held;
use eframe::egui::Context;
use ferris_luanti::proto::message::ToClient;
use ferris_luanti::proto::wire::V3f;
use ferris_luanti::screenshot::{self, Light, Scene, Screen, View};
use ferris_luanti::session::{Event, Mirror, SessionError};
use ferris_luanti::viewer::link::{Menu, ToViewer};
use ferris_luanti_render::form::Drawn;
use ferris_luanti_render::image::Image;

use crate::Tab;
use crate::forms;
use crate::media::Pictures;
use crate::xray::XRay;

/// How often the world is built again at most.
pub(crate) const REDRAW: Duration = Duration::from_millis(50);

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
            noclip,
        } => {
            copy.place(V3f { x, y, z }, pitch, yaw, wield_index);
            copy.set_noclip(noclip);
            Some(Ok(Vec::new()))
        }
        _ => None,
    }
}

/// What the thread is told.
enum News {
    Frame(ToViewer),
    Pictures(Option<Pictures>),
    Wanted(Wanted),
}

/// How the window wants the world.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wanted {
    /// Where the player is seen from.
    pub(crate) view: View,
    /// How the world is lit.
    pub(crate) light: Light,
    /// The nodes to see through, while X-ray is on.
    pub(crate) xray: Option<Arc<XRay>>,
    /// In pixels.
    pub(crate) size: [u32; 2],
    /// The tab of the side column looked at.
    pub(crate) tab: Tab,
    /// How wide its picture may be, in pixels; 0 while there is none to draw.
    pub(crate) side_width: u32,
    /// How many pixels a point of the window is.
    pub(crate) scale: f32,
    /// The items on the pointer.
    pub(crate) held: Option<Held>,
    /// What has been changed in the form over the view, and in the
    /// inventory screen.
    pub(crate) popup_edits: Edits,
    pub(crate) side_edits: Edits,
}

/// A scene, and what its textures are made from.
#[derive(Debug)]
pub(crate) struct Built {
    /// The world without what moves in it, which the window draws itself.
    pub(crate) scene: Scene,
    /// How the player and the light are seen in it.
    pub(crate) view: View,
    pub(crate) light: Light,
    pub(crate) pictures: Pictures,
}

/// What lies in front of the world. It is quick to draw and does not wait
/// for the world.
#[derive(Debug)]
pub(crate) struct Front {
    /// The player's screen, see-through where it has nothing, once the
    /// window's size is known.
    pub(crate) screen: Option<Image>,
    /// The picture of a tab, if one was wanted and there is one.
    pub(crate) side: Option<(Tab, Option<Laid>)>,
    /// The form over the view, if the bot has one open.
    pub(crate) popup: Option<Laid>,
    /// The picture of the items on the pointer.
    pub(crate) cursor: Option<Drawn>,
}

/// How often what is in front of the world is drawn again at most.
const REFRESH: Duration = Duration::from_millis(30);

/// The threads that build the pictures of one copy of the bot's state.
/// Dropping it ends them.
#[derive(Debug)]
pub(crate) struct Builder {
    world: Sender<News>,
    front: Sender<News>,
    built: Receiver<Built>,
    fronts: Receiver<Front>,
}

impl Builder {
    /// Starts one on two copies of the same, one for each thread, whose times
    /// are counted from `started`. `ctx` is told to repaint when there is a
    /// picture.
    pub(crate) fn new(copies: [Mirror; 2], started: Instant, ctx: Context) -> Self {
        let [for_world, for_front] = copies;
        let (world, heard) = channel();
        let (to, built) = channel();
        let repaint = ctx.clone();
        thread::spawn(move || {
            let news = Heard::new(for_world, started, heard);
            build_world(news, &to, &repaint);
        });
        let (front, heard) = channel();
        let (to, fronts) = channel();
        thread::spawn(move || {
            let news = Heard::new(for_front, started, heard);
            build_front(news, &to, &ctx);
        });
        Self {
            world,
            front,
            built,
            fronts,
        }
    }

    pub(crate) fn hear(&self, frame: &ToViewer) {
        // a thread is gone only if it panicked: then it draws nothing more
        let _ = self.world.send(News::Frame(frame.clone()));
        let _ = self.front.send(News::Frame(frame.clone()));
    }

    pub(crate) fn take_pictures(&self, pictures: Option<&Pictures>) {
        let _ = self.world.send(News::Pictures(pictures.cloned()));
        let _ = self.front.send(News::Pictures(pictures.cloned()));
    }

    pub(crate) fn want(&self, wanted: Wanted) {
        let _ = self.world.send(News::Wanted(wanted.clone()));
        let _ = self.front.send(News::Wanted(wanted));
    }

    /// The latest scene since the last call, if there is one.
    pub(crate) fn latest(&self) -> Option<Built> {
        self.built.try_iter().last()
    }

    /// The latest of what is in front since the last call, if there is any.
    pub(crate) fn latest_front(&self) -> Option<Front> {
        self.fronts.try_iter().last()
    }
}

/// What one thread has been told.
struct Heard {
    copy: Mirror,
    started: Instant,
    news: Receiver<News>,
    pictures: Option<Pictures>,
    wanted: Option<Wanted>,
    menu: Option<Menu>,
    changed: bool,
    last: Option<Instant>,
}

impl Heard {
    fn new(copy: Mirror, started: Instant, news: Receiver<News>) -> Self {
        Self {
            copy,
            started,
            news,
            pictures: None,
            wanted: None,
            menu: None,
            changed: false,
            last: None,
        }
    }

    /// Whether everything a picture is drawn with is here.
    fn complete(&self) -> bool {
        self.pictures.as_ref().is_some_and(|pictures| {
            let (here, all) = pictures.count();
            here == all
        })
    }

    /// Waits until there is something to draw anew, at most so often. Gives
    /// what it is drawn with, or `None` once no more will come.
    fn due(&mut self, often: Duration) -> Option<Pictures> {
        loop {
            let first = if self.changed && self.complete() {
                let rest = self
                    .last
                    .map_or(Duration::ZERO, |at| often.saturating_sub(at.elapsed()));
                self.news.recv_timeout(rest)
            } else {
                self.news.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match first {
                // with whatever else has come meanwhile
                Ok(first) => {
                    let rest: Vec<_> = self.news.try_iter().collect();
                    for news in std::iter::once(first).chain(rest) {
                        self.take(news);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
            let due = self.last.is_none_or(|at| at.elapsed() >= often);
            if self.changed && due && self.complete() {
                self.changed = false;
                return self.pictures.clone();
            }
        }
    }

    fn take(&mut self, news: News) {
        match news {
            News::Frame(ToViewer::Form(open)) => self.menu = open,
            News::Frame(frame) => {
                // the window's copy says what is wrong with it
                let _ = follow(&mut self.copy, &frame, self.started.elapsed());
            }
            News::Pictures(new) => self.pictures = new,
            News::Wanted(new) => self.wanted = Some(new),
        }
        self.changed = true;
    }

    fn view(&self) -> View {
        self.wanted
            .as_ref()
            .map_or(View::FirstPerson, |wanted| wanted.view)
    }

    fn light(&self) -> Light {
        self.wanted
            .as_ref()
            .map_or(Light::Server, |wanted| wanted.light)
    }
}

fn build_world(mut news: Heard, to: &Sender<Built>, ctx: &Context) {
    let mut kept = screenshot::Chunks::default();
    // what the faces kept were made with
    let mut made_with = None;
    while let Some(pictures) = news.due(REDRAW) {
        let mut media = |name: &str| pictures.get(name);
        let (view, light) = (news.view(), news.light());
        let xray = news.wanted.as_ref().and_then(|wanted| wanted.xray.clone());
        // another picture or another X-ray has every face made anew
        let with = (pictures.count(), xray.clone());
        if made_with.as_ref() != Some(&with) {
            kept = screenshot::Chunks::default();
            made_with = Some(with);
        }
        let scene = screenshot::still_kept(
            news.copy.session(),
            news.started.elapsed(),
            &mut media,
            view,
            light,
            &mut |node| {
                if let Some(xray) = &xray {
                    xray.redefine(node);
                }
            },
            &mut kept,
        );
        // it fails until the bot is placed and the definitions have come
        let Ok(scene) = scene else {
            continue;
        };
        news.last = Some(Instant::now());
        let built = Built {
            scene,
            view,
            light,
            pictures,
        };
        if to.send(built).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn build_front(mut news: Heard, to: &Sender<Front>, ctx: &Context) {
    while let Some(pictures) = news.due(REFRESH) {
        let mut media = |name: &str| pictures.get(name);
        let (view, light) = (news.view(), news.light());
        let wanted = news.wanted.as_ref();
        let session = news.copy.session();
        let now = news.started.elapsed();
        let screen = wanted.and_then(|&Wanted { size, scale, .. }| {
            if size.contains(&0) {
                return None;
            }
            let camera = screenshot::camera(session, view).ok()?;
            let mut image = Image::new(size[0], size[1], [0; 4]);
            let how = Screen {
                view,
                light,
                hud: true,
                scale,
            };
            let drawn = screenshot::screen(&mut image, session, now, &mut media, &camera, &how);
            drawn.is_ok().then_some(image)
        });
        let side = wanted.filter(|wanted| wanted.side_width > 0).map(|wanted| {
            let (width, scale) = (wanted.side_width, wanted.scale);
            let held = wanted.held.as_ref();
            let drawn = match wanted.tab {
                Tab::Inventory => {
                    let edits = &wanted.side_edits;
                    forms::inventory(session, &mut media, width, scale, held, edits)
                }
                Tab::Armor => forms::armor(session, &mut media, width, scale, held),
                Tab::Ender => forms::ender(session, &mut media, width, scale, held),
                Tab::Options => None,
            };
            (wanted.tab, drawn)
        });
        let popup = wanted.zip(news.menu.as_ref()).and_then(|(wanted, menu)| {
            let held = wanted.held.as_ref();
            let (size, scale) = (wanted.size, wanted.scale);
            let edits = &wanted.popup_edits;
            forms::popup(session, &mut media, menu, size, scale, held, edits)
        });
        let cursor = wanted.and_then(|wanted| {
            let side = (40.0 * wanted.scale) as u32;
            forms::cursor(session, &mut media, wanted.held.as_ref()?, side)
        });
        news.last = Some(Instant::now());
        let front = Front {
            screen,
            side,
            popup,
            cursor,
        };
        if to.send(front).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}
