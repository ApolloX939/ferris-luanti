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
    /// What lies over it, see-through where the player's screen has nothing,
    /// once the window's size is known.
    pub(crate) screen: Option<Image>,
    /// The picture of a tab, if one was wanted and there is one.
    pub(crate) side: Option<(Tab, Option<Laid>)>,
    /// The form over the view, if the bot has one open.
    pub(crate) popup: Option<Laid>,
    /// The picture of the items on the pointer.
    pub(crate) cursor: Option<Drawn>,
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

    pub(crate) fn want(&self, wanted: Wanted) {
        let _ = self.news.send(News::Wanted(wanted));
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
    let mut wanted: Option<Wanted> = None;
    let mut menu: Option<Menu> = None;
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
                        News::Frame(ToViewer::Form(open)) => menu = open,
                        News::Frame(frame) => {
                            // the window's copy says what is wrong with it
                            let _ = follow(&mut copy, &frame, started.elapsed());
                        }
                        News::Pictures(new) => pictures = new,
                        News::Wanted(new) => wanted = Some(new),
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
        let mut media = |name: &str| pictures.get(name);
        let view = wanted
            .as_ref()
            .map_or(View::FirstPerson, |wanted| wanted.view);
        let light = wanted.as_ref().map_or(Light::Server, |wanted| wanted.light);
        let xray = wanted.as_ref().and_then(|wanted| wanted.xray.clone());
        let scene = screenshot::still_redefined(
            copy.session(),
            started.elapsed(),
            &mut media,
            view,
            light,
            &mut |node| {
                if let Some(xray) = &xray {
                    xray.redefine(node);
                }
            },
        );
        // it fails until the bot is placed and the definitions have come
        let Ok(scene) = scene else {
            continue;
        };
        let screen = wanted.as_ref().and_then(|&Wanted { size, scale, .. }| {
            if size.contains(&0) {
                return None;
            }
            let mut image = Image::new(size[0], size[1], [0; 4]);
            let how = Screen {
                view,
                light,
                hud: true,
                scale,
            };
            let drawn = screenshot::screen(
                &mut image,
                copy.session(),
                started.elapsed(),
                &mut media,
                &scene.camera,
                &how,
            );
            drawn.is_ok().then_some(image)
        });
        let side = wanted
            .as_ref()
            .filter(|wanted| wanted.side_width > 0)
            .map(|wanted| {
                let (width, scale) = (wanted.side_width, wanted.scale);
                let session = copy.session();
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
        let popup = wanted
            .as_ref()
            .zip(menu.as_ref())
            .and_then(|(wanted, menu)| {
                let held = wanted.held.as_ref();
                let (size, scale) = (wanted.size, wanted.scale);
                let edits = &wanted.popup_edits;
                forms::popup(copy.session(), &mut media, menu, size, scale, held, edits)
            });
        let cursor = wanted.as_ref().and_then(|wanted| {
            let side = (40.0 * wanted.scale) as u32;
            forms::cursor(copy.session(), &mut media, wanted.held.as_ref()?, side)
        });
        last = Some(Instant::now());
        let built = Built {
            scene,
            view,
            light,
            pictures: pictures.clone(),
            screen,
            side,
            popup,
            cursor,
        };
        if to.send(built).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}
