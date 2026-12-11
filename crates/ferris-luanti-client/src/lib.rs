//! A viewer showing what a ferris-luanti bot sees.
//!
//! The window has the view of the world with the player's position and the chat
//! under it, and a column that can be hidden: tabs over what the bot program
//! says it is doing. It connects to a bot that accepts viewers
//! (`ferris_luanti::viewer`) from a form, or from the command line.

mod edits;
mod forms;
pub mod gpu;
mod handling;
mod items;
mod keys;
mod link;
mod media;
mod motion;
mod pilot;
mod saved;
#[cfg(test)]
mod testing;
mod view;
mod xray;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use egui::{CentralPanel, Panel, ScrollArea, TextEdit, Ui};
use ferris_luanti::proto::formspec::Formspec;
use ferris_luanti::proto::message::ChatKind;
use ferris_luanti::proto::text::unescape_enriched;
use ferris_luanti::proto::wire::V3s16;
use ferris_luanti::screenshot::{self, Light, Pose, View};
use ferris_luanti::session::{Event, Mirror};
use ferris_luanti::viewer::Asker;
pub use ferris_luanti::viewer::link::Control;
use ferris_luanti::viewer::link::{Menu, Status, ToBot, ToViewer};
use ferris_luanti_render::camera::Camera;
use ferris_luanti_render::form::{self, Drawn, Tip};
use ferris_luanti_render::image::Image;
use ferris_luanti_render::scene::Mesh;

use forms::Laid;
use gpu::Painter;
use keys::{Action, Keys};
use link::{Heard, Link};
use media::Pictures;
use motion::Motion;
use pilot::Pilot;
use saved::Saved;
use view::{Builder, Built, Wanted};
use xray::XRay;

/// A form's picture in the window.
struct FormPicture {
    picture: egui::TextureHandle,
    /// What is said of its parts.
    tips: Vec<Tip>,
    /// The color the form has around it.
    behind: Option<[u8; 4]>,
    /// Its slots, the lists a shift-click goes round, and its window.
    spots: Vec<([i32; 4], items::Spot)>,
    ring: items::Ring,
    window: [i32; 4],
    /// What takes input, and the form it is answered from.
    controls: Vec<form::Control>,
    spec: Formspec,
}

/// What a bot says of the server it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Joined {
    server: Option<String>,
    player_name: String,
    protocol: u16,
}

/// How many lines of chat and of activity are kept.
const KEPT: usize = 500;

/// How the bot stands with its server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Connection {
    /// The viewer is not connected to a bot.
    #[default]
    NoBot,
    /// The bot is joining.
    Connecting,
    /// The bot is on the server.
    Playing,
    /// The bot lost the server and is coming back.
    Reconnecting,
    /// The server put the bot out, for this reason.
    Kicked(String),
    /// The player is dead.
    Died,
    /// The bot has closed its connection to the server.
    Closed,
}

impl Connection {
    fn text(&self) -> String {
        match self {
            Self::NoBot => "No bot connected".into(),
            Self::Connecting => "Connecting".into(),
            Self::Playing => "Playing".into(),
            Self::Reconnecting => "Reconnecting".into(),
            Self::Kicked(reason) => format!("Kicked: {reason}"),
            Self::Died => "Died".into(),
            Self::Closed => "The bot's connection is closed".into(),
        }
    }
}

/// How control of the bot stands, in words.
fn control_text(control: Control) -> &'static str {
    match control {
        Control::WatchOnly => "👁 Watch only",
        Control::Off => "🔒 Control is off",
        Control::NotFromHere => "🔒 No control from another computer with this token",
        Control::Free => "🔓 Control is free",
        Control::Yours => "🎮 You have control",
        Control::Taken => "👥 Another viewer has control",
    }
}

/// What is known of the bot being watched.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Watched {
    /// How the bot stands with its server.
    pub connection: Connection,
    /// Where the player is, in nodes.
    pub position: Option<[f64; 3]>,
    /// Lines of chat, oldest first.
    pub chat: Vec<String>,
    /// What the bot program says it is doing, oldest first.
    pub activity: Vec<String>,
    /// Whether the bot can be controlled.
    pub control: Control,
    /// Whether the game has armor.
    pub has_armor: bool,
    /// Whether there is an ender or void chest.
    pub has_ender_chest: bool,
}

/// A tab of the side column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// The inventory screen the server sends.
    #[default]
    Inventory,
    /// The armor worn.
    Armor,
    /// What is in the ender or void chest.
    Ender,
    /// The viewer's settings, and the connections'.
    Options,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Inventory => "Inv",
            Self::Armor => "Armor",
            Self::Ender => "Ender",
            Self::Options => "Options",
        }
    }

    /// What it says while there is nothing to put in it.
    fn empty(self) -> &'static str {
        match self {
            Self::Inventory => "No inventory yet",
            Self::Armor => "No armor yet",
            Self::Ender => "Nothing seen in the chest yet",
            Self::Options => "",
        }
    }
}

/// A dig the bot has under way, by the window's clock.
#[derive(Debug, Clone, Copy)]
struct Cracking {
    node: V3s16,
    started: Duration,
    takes: Duration,
}

/// The viewer's window.
pub struct Viewer {
    cracking: Option<Cracking>,
    /// The items on the pointer, and their picture.
    hand: items::Hand,
    held_picture: Option<egui::TextureHandle>,
    /// The slot the pointer was last on.
    entered: Option<items::Spot>,
    /// Where the pictures of the forms were last shown.
    popup_area: Option<egui::Rect>,
    side_area: Option<egui::Rect>,
    /// Whether I opened the inventory, or a form the mouse, while steering.
    to_inventory: bool,
    form_took: bool,
    /// Whether this frame's clicks were a form's.
    handled: bool,
    /// What has been changed in the forms, and what the forms were then.
    popup_edits: edits::Edits,
    side_edits: edits::Edits,
    edited_popup: Option<Menu>,
    edited_side: String,
    /// What is shown.
    pub watched: Watched,
    /// The bot's address, as in the form.
    address: String,
    /// Its token, as in the form.
    token: String,
    /// Why there is no link, if something went wrong.
    problem: Option<String>,
    link: Option<Link>,
    /// What the bot is told things through.
    asker: Option<Asker>,
    /// What it was told.
    #[cfg(test)]
    asked: Vec<ToBot>,
    /// The mouse and keys, while they steer the bot.
    pilot: Pilot,
    keys: Keys,
    /// The action whose key is being chosen, in the options.
    binding: Option<Action>,
    /// The line of chat being written.
    line: String,
    /// Whether the chat's field is to be written in.
    say_now: bool,
    /// Whether the mouse is captured again once the line is said.
    recapture: bool,
    /// Where the view is in the window.
    view_area: egui::Rect,
    /// The address of the bot there is a link to.
    bot_address: Option<String>,
    /// What that bot says of its server.
    joined: Option<Joined>,
    /// The folder media files are kept in.
    media_folder: PathBuf,
    /// The textures and models, as far as they have been fetched; `Some(None)`
    /// if the bot has none to give.
    pictures: Option<Option<Pictures>>,
    /// The bot's state, rebuilt from what it sends.
    copy: Option<Mirror>,
    /// How big the world's picture should be, in pixels.
    view_size: [u32; 2],
    /// How many pixels a point of the window is.
    scale: f32,
    /// What the builder was last told is wanted.
    told: Option<Wanted>,
    /// Where the player is seen from.
    view: View,
    /// How the world is lit.
    light: Light,
    /// Whether the chosen nodes are seen through.
    xray_on: bool,
    xray: XRay,
    /// The file the options are kept in, if they are, and what is in it.
    options_file: Option<(PathBuf, Saved)>,
    /// What the list of nodes is narrowed to.
    node_search: String,
    /// The picture of the tab looked at.
    side_picture: Option<FormPicture>,
    /// The tab it is of.
    pictured: Tab,
    /// A drawing of it that is not in the window yet; `Some(None)` if there
    /// is none to show.
    new_side: Option<Option<Laid>>,
    /// How wide it may be, in pixels; 0 while the tab has no picture.
    side_width: u32,
    /// The form the bot has open.
    menu: Option<Menu>,
    /// Its picture, over the view.
    popup: Option<FormPicture>,
    /// A drawing of it that is not in the window yet.
    new_popup: Option<Option<Laid>>,
    new_held: Option<Option<Drawn>>,
    /// Whether the person watching has put it away.
    popup_hidden: bool,
    /// A drawing of the player's screen that has not been taken.
    screen: Option<Image>,
    /// That drawing, in the window.
    overlay: Option<egui::TextureHandle>,
    /// Builds the scenes of the copy.
    builder: Option<Builder>,
    /// The last scene built.
    built: Option<Built>,
    /// That scene's world, once it is on the card.
    world: Option<gpu::World>,
    /// Where the bot and what moves around it are shown.
    motion: Motion,
    /// What is read once to draw what moves.
    models: screenshot::Cache,
    /// Where it was last seen from, and what moves as it was drawn.
    moving: Option<(Camera, Mesh)>,
    /// Whether something is still on its way.
    in_motion: bool,
    /// Whether the last scene is not in the picture yet.
    changed: bool,
    /// For the threads to ask for a repaint through.
    ctx: egui::Context,
    /// Whether the textures on the card are of an earlier server.
    new_server: bool,
    painted_size: [u32; 2],
    painter: Option<Painter>,
    /// The world's picture, as the window knows it.
    surface: Option<egui::TextureId>,
    /// Whether the picture is of the bot now asked for.
    shown: bool,
    /// What the copy's times are counted from.
    started: Instant,
    tab: Tab,
    side_open: bool,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            watched: Watched::default(),
            address: String::new(),
            token: String::new(),
            problem: None,
            link: None,
            asker: None,
            #[cfg(test)]
            asked: Vec::new(),
            cracking: None,
            hand: items::Hand::default(),
            held_picture: None,
            entered: None,
            popup_area: None,
            side_area: None,
            to_inventory: false,
            form_took: false,
            handled: false,
            popup_edits: edits::Edits::default(),
            side_edits: edits::Edits::default(),
            edited_popup: None,
            edited_side: String::new(),
            pilot: Pilot::default(),
            keys: Keys::default(),
            binding: None,
            line: String::new(),
            say_now: false,
            recapture: false,
            view_area: egui::Rect::ZERO,
            bot_address: None,
            joined: None,
            media_folder: media::usual_folder(),
            pictures: None,
            copy: None,
            view_size: [0, 0],
            scale: 1.0,
            told: None,
            view: View::FirstPerson,
            light: Light::Server,
            xray_on: false,
            xray: XRay::default(),
            node_search: String::new(),
            options_file: None,
            screen: None,
            overlay: None,
            side_picture: None,
            pictured: Tab::default(),
            new_side: None,
            side_width: 0,
            menu: None,
            popup: None,
            new_popup: None,
            new_held: None,
            popup_hidden: false,
            builder: None,
            built: None,
            world: None,
            motion: Motion::default(),
            models: screenshot::Cache::default(),
            moving: None,
            in_motion: false,
            changed: false,
            ctx: egui::Context::default(),
            new_server: false,
            painted_size: [0, 0],
            painter: None,
            surface: None,
            shown: false,
            started: Instant::now(),
            tab: Tab::default(),
            side_open: true,
        }
    }
}

impl Viewer {
    /// The tabs there are: armor and the ender chest only where the game has
    /// them.
    pub fn tabs(&self) -> Vec<Tab> {
        let watched = &self.watched;
        [
            Some(Tab::Inventory),
            watched.has_armor.then_some(Tab::Armor),
            watched.has_ender_chest.then_some(Tab::Ender),
            Some(Tab::Options),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Takes up the options kept in `file`, and keeps them there from now
    /// on. X-ray is off, whatever it was.
    pub fn keep_options_in(&mut self, file: PathBuf) {
        let saved = Saved::read(&file);
        self.view = saved.view;
        self.light = saved.light;
        self.xray = saved.xray.clone();
        self.keys = saved.keys.clone();
        self.options_file = Some((file, saved));
    }

    /// Where the options are usually kept, if this system says where.
    pub fn usual_options_file() -> Option<PathBuf> {
        saved::usual_file()
    }

    /// Writes the options down, if they have changed.
    fn save_options(&mut self) {
        let Some((file, kept)) = &mut self.options_file else {
            return;
        };
        if (kept.view, kept.light, &kept.xray, &kept.keys)
            == (self.view, self.light, &self.xray, &self.keys)
        {
            return;
        }
        *kept = Saved {
            view: self.view,
            light: self.light,
            xray: self.xray.clone(),
            keys: self.keys.clone(),
        };
        if let Err(error) = kept.write(file) {
            eprintln!("could not keep the options: {error}");
        }
    }

    /// Fills in the connect form and, with both, submits it.
    pub fn start(&mut self, arguments: Arguments, ctx: &egui::Context) {
        let both = arguments.address.is_some() && arguments.token.is_some();
        if let Some(folder) = arguments.media_cache {
            self.media_folder = folder;
        }
        if let Some(address) = arguments.address {
            self.address = address;
        }
        if let Some(token) = arguments.token {
            self.token = token;
        }
        if both {
            self.connect(ctx);
        }
    }

    fn connect(&mut self, ctx: &egui::Context) {
        self.disconnect();
        // another bot's last picture is not this one's
        self.shown = false;
        self.drop_scene();
        self.builder = None;
        self.screen = None;
        self.overlay = None;
        self.side_picture = None;
        self.new_side = None;
        self.close_form();
        self.ctx = ctx.clone();
        self.watched = Watched {
            connection: Connection::Connecting,
            ..Watched::default()
        };
        self.problem = None;
        let address = self.address.trim().to_string();
        let token = self.token.trim().to_string();
        let folder = self.media_folder.clone();
        self.bot_address = Some(address.clone());
        self.link = Some(Link::new(address, token, folder, ctx.clone()));
    }

    fn disconnect(&mut self) {
        self.link = None;
        self.asker = None;
        self.bot_address = None;
        // nobody controls a bot through no link
        self.watched.control = Control::WatchOnly;
        self.joined = None;
        self.copy = None;
        self.pictures = None;
        self.close_form();
        // what was last known of a bot that is gone is still true of it
        if !matches!(
            self.watched.connection,
            Connection::Kicked(_) | Connection::Closed
        ) {
            self.watched.connection = Connection::NoBot;
        }
    }

    /// Takes in what the bot has sent since the last call.
    pub fn listen(&mut self) {
        while let Some(link) = &self.link {
            match link.heard.try_recv() {
                Ok(Heard::Open(asker)) => self.asker = Some(asker),
                Ok(Heard::Frame(frame)) => self.hear(frame),
                Ok(Heard::Media(pictures)) => self.take_pictures(pictures),
                Ok(Heard::Over(why)) => {
                    self.disconnect();
                    self.problem = Some(why);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.disconnect(),
            }
        }
    }

    /// Takes in one thing a bot sent.
    pub fn hear(&mut self, frame: ToViewer) {
        let now = self.started.elapsed();
        let applied = match frame {
            ToViewer::Refused(why) => {
                self.disconnect();
                self.problem = Some(why);
                return;
            }
            ToViewer::Welcome {
                player_name,
                protocol,
                server,
            } => {
                self.joined = Some(Joined {
                    server,
                    player_name: player_name.clone(),
                    protocol,
                });
                self.watched.position = None;
                self.watched.chat.clear();
                self.copy = None;
                self.builder = None;
                self.pictures = None;
                self.close_form();
                self.new_server = true;
                self.drop_scene();
                self.cracking = None;
                // one copy for the window and one for each thread that builds
                let new = || Mirror::new(&player_name, protocol, now);
                let copies = new().and_then(|copy| Ok((copy, [new()?, new()?])));
                copies.map(|(copy, others)| {
                    self.copy = Some(copy);
                    self.builder = Some(Builder::new(others, self.started, self.ctx.clone()));
                    self.told = None;
                    self.tell();
                    Vec::new()
                })
            }
            ToViewer::Status(status) => {
                self.watched.connection = match status {
                    Status::Connecting => Connection::Connecting,
                    Status::Playing => Connection::Playing,
                    Status::Reconnecting => Connection::Reconnecting,
                    Status::Died => Connection::Died,
                    Status::Denied(why) => Connection::Kicked(why),
                    Status::Closed => Connection::Closed,
                };
                return;
            }
            ToViewer::Form(ref menu) => {
                self.close_form();
                self.menu.clone_from(menu);
                if let Some(builder) = &self.builder {
                    builder.hear(&frame);
                }
                return;
            }
            ToViewer::Activity(text) => {
                keep(&mut self.watched.activity, &text);
                return;
            }
            ToViewer::Digging(dig) => {
                let now = self.started.elapsed();
                self.cracking = dig.and_then(|dig| {
                    // a time that is none is no dig to show
                    let takes = Duration::try_from_secs_f32(dig.takes).ok()?;
                    let so_far = Duration::try_from_secs_f32(dig.so_far).ok()?;
                    let [x, y, z] = dig.position;
                    (!takes.is_zero()).then(|| Cracking {
                        node: V3s16 { x, y, z },
                        started: now.saturating_sub(so_far),
                        takes,
                    })
                });
                return;
            }
            ToViewer::Control(control) => {
                self.watched.control = control;
                return;
            }
            // what changes the state; the link's thread sees to the media
            frame => {
                let Some(copy) = &mut self.copy else {
                    return;
                };
                let Some(applied) = view::follow(copy, &frame, now) else {
                    return;
                };
                if let Some(builder) = &self.builder {
                    builder.hear(&frame);
                }
                applied
            }
        };
        match applied {
            Ok(events) => self.follow(&events),
            Err(error) => {
                self.disconnect();
                self.problem = Some(format!("Could not follow the bot: {error}"));
            }
        }
    }

    /// Shows what the copy's changes changed.
    fn follow(&mut self, events: &[Event]) {
        for event in events {
            if let Event::Chat {
                kind,
                sender,
                message,
                ..
            } = event
            {
                let line = match kind {
                    ChatKind::Normal if !sender.is_empty() => format!("<{sender}> {message}"),
                    _ => message.clone(),
                };
                keep(&mut self.watched.chat, &unescape_enriched(&line));
            }
        }
        if let Some(copy) = &self.copy {
            self.watched.has_armor = forms::has_armor(copy.session());
            self.watched.has_ender_chest = forms::has_ender_chest(copy.session());
            self.watched.position = copy
                .session()
                .player()
                .position()
                .map(|at| [at.x, at.y, at.z].map(f64::from));
        }
    }

    fn take_pictures(&mut self, pictures: Option<Pictures>) {
        if let Some(builder) = &self.builder {
            builder.take_pictures(pictures.as_ref());
        }
        self.pictures = Some(pictures);
    }

    /// The media file of this name, once it has been fetched.
    pub fn media(&self, name: &str) -> Option<Vec<u8>> {
        let pictures = self.pictures.as_ref()?.as_ref()?;
        pictures.get(name)
    }

    /// Tells the builder what is wanted, if that has changed.
    fn tell(&mut self) {
        let wanted = Wanted {
            view: self.view,
            xray: self.xray_on.then(|| Arc::new(self.xray.clone())),
            // what is behind a node seen through has no light of its own
            light: if self.xray_on {
                Light::Full
            } else {
                self.light
            },
            size: self.view_size,
            tab: self.tab,
            side_width: self.side_width,
            scale: self.scale,
            held: self.hand.held.clone(),
            popup_edits: self.popup_edits.clone(),
            side_edits: self.side_edits.clone(),
        };
        if let Some(builder) = &self.builder
            && self.told.as_ref() != Some(&wanted)
        {
            builder.want(wanted.clone());
            self.told = Some(wanted);
        }
    }

    /// Takes in what the builder has made.
    fn receive(&mut self) {
        self.tell();
        if let Some(mut front) = self.builder.as_ref().and_then(Builder::latest_front) {
            if let Some(screen) = front.screen.take() {
                self.screen = Some(screen);
            }
            // while the tab is away, the last drawing is kept
            if let Some((tab, drawn)) = front.side.take()
                && tab == self.tab
                && self.side_width > 0
            {
                self.pictured = tab;
                self.new_side = Some(drawn);
            }
            if self.menu.is_some() {
                self.new_popup = Some(front.popup.take());
            }
            self.new_held = Some(front.cursor.take());
        }
        if let Some(built) = self.builder.as_ref().and_then(Builder::latest) {
            // a file that was not there may be now
            let had = self.built.as_ref().map(|old| old.pictures.count());
            if had != Some(built.pictures.count()) {
                self.models = screenshot::Cache::default();
                self.world = None;
            }
            // putting a world on the card takes a while, so one that is the
            // same stays there
            let old = self.built.as_ref();
            if old.is_none_or(|old| old.scene.mesh != built.scene.mesh) {
                self.world = None;
            }
            self.built = Some(built);
            self.changed = true;
        }
        self.look_at_held();
    }

    /// A new drawing of the player's screen, if there is one: see-through
    /// where it has nothing, to lie over the world. It is built with the
    /// scenes, so it is not there at once.
    pub fn take_screen(&mut self) -> Option<Image> {
        self.receive();
        self.screen.take()
    }

    /// Forgets what was drawn of a world.
    fn drop_scene(&mut self) {
        self.built = None;
        self.world = None;
        self.moving = None;
        self.motion = Motion::default();
        self.in_motion = false;
    }

    /// Shows what moves a step further on its way, and says whether it is
    /// drawn any differently for that.
    fn move_on(&mut self) -> bool {
        self.in_motion = false;
        let (Some(copy), Some(built)) = (&mut self.copy, &self.built) else {
            // what was last seen of a bot that is gone stays
            return false;
        };
        // what the player points at, with one's own look if steering
        let player = copy.session().player();
        let (pitch, yaw) = self.pilot.look.unwrap_or((player.pitch(), player.yaw()));
        let pointed = copy.pointed(pitch, yaw, !self.pilot.digging());
        let session = copy.session();
        let now = self.started.elapsed();
        let player = session.player();
        let pose = player.position().map(|feet| Pose {
            feet,
            pitch: player.pitch(),
            yaw: player.yaw(),
        });
        let objects = session
            .world()
            .objects()
            .map(|o| (o.id, o.position, o.rotation));
        let (mut shown, in_motion) = self.motion.sample(now, pose, objects);
        // one's own look is not waited for
        if let (Some((pitch, yaw)), Some(own)) = (self.pilot.look, shown.player.as_mut()) {
            (own.pitch, own.yaw) = (pitch, yaw);
        }
        self.in_motion = in_motion;
        shown.outline = pointed.map_or_else(Vec::new, |pointed| pointed.boxes);
        if let Some(dig) = self.cracking {
            let so_far = now.saturating_sub(dig.started).as_secs_f32();
            let done = (so_far / dig.takes.as_secs_f32()).min(1.0);
            shown.crack = Some((dig.node, done));
            // the cracks spread on without anything being heard
            self.in_motion |= done < 1.0;
        }
        let pictures = &built.pictures;
        let mut media = |name: &str| pictures.get(name);
        let Ok((mesh, camera)) = screenshot::moving(
            session,
            now,
            &mut media,
            built.view,
            built.light,
            &shown,
            &mut self.models,
        ) else {
            return false;
        };
        let drawn = Some((camera, mesh));
        let differs = drawn != self.moving;
        self.moving = drawn;
        differs
    }

    /// A new picture of the world from the bot's eyes, if there is a new
    /// scene, something in it has moved or the window's part for it has
    /// another size. The scenes are built on another thread, so one is not
    /// there at once.
    pub fn draw_world(&mut self, painter: &mut Painter) -> Option<wgpu::Texture> {
        self.receive();
        let size = self.view_size;
        let moved = self.move_on();
        if !(moved || self.changed || size != self.painted_size) || size.contains(&0) {
            return None;
        }
        let Built {
            scene, pictures, ..
        } = self.built.as_ref()?;
        if std::mem::take(&mut self.new_server) {
            painter.forget();
        }
        let mut media = |name: &str| pictures.get(name);
        let world = self
            .world
            .get_or_insert_with(|| painter.upload(&scene.mesh, &mut media));
        let nothing = Mesh::default();
        let (camera, moving) = self
            .moving
            .as_ref()
            .map_or((&scene.camera, &nothing), |(camera, mesh)| (camera, mesh));
        let picture = painter.paint_with(world, moving, camera, size, scene.sky, &mut media);
        self.changed = false;
        self.painted_size = size;
        Some(picture)
    }

    /// Draws the world anew if it is time to, and hands the picture to the
    /// window.
    fn update_view(&mut self, ctx: &egui::Context, state: &RenderState) {
        let mut painter = self
            .painter
            .take()
            .unwrap_or_else(|| Painter::new(&state.device, &state.queue));
        let drawn = self.draw_world(&mut painter);
        self.painter = Some(painter);
        // the next step of what is on its way may not differ yet
        if self.in_motion {
            ctx.request_repaint();
        }
        if let Some(picture) = drawn {
            let view = picture.create_view(&Default::default());
            let mut renderer = state.renderer.write();
            let filter = wgpu::FilterMode::Nearest;
            match self.surface {
                Some(id) => {
                    renderer.update_egui_texture_from_wgpu_texture(
                        &state.device,
                        &view,
                        filter,
                        id,
                    );
                }
                None => {
                    self.surface =
                        Some(renderer.register_native_texture(&state.device, &view, filter));
                }
            }
            self.shown = true;
            ctx.request_repaint();
        }
    }

    /// Takes down the form over the view.
    fn close_form(&mut self) {
        self.menu = None;
        self.popup = None;
        self.new_popup = None;
        self.popup_hidden = false;
    }

    /// The tab's picture, with what is under the pointer said.
    fn show_side_picture(&mut self, ui: &mut Ui) {
        let Some(shown) = &self.side_picture else {
            return;
        };
        // what is laid over the picture borrows all of the window
        let size = shown.picture.size_vec2() / ui.ctx().pixels_per_point();
        let name = match self.pictured {
            Tab::Armor => "Worn armor",
            Tab::Ender => "Ender chest",
            Tab::Inventory | Tab::Options => "Inventory screen",
        };
        ScrollArea::vertical().id_salt(name).show(ui, |ui| {
            let Some(shown) = &self.side_picture else {
                return;
            };
            let (area, response) = ui.allocate_exact_size(size, egui::Sense::hover());
            if let Some(color) = shown.behind_color() {
                ui.painter().rect_filled(area, 0.0, color);
            }
            shown.show(ui, response, area, name);
            self.side_area = Some(area);
            self.work_controls(ui, handling::Which::Side, area);
        });
    }

    /// The form the bot has open, over the view in `view`, and the button
    /// that puts it away.
    fn show_popup(&mut self, ui: &mut Ui, view: egui::Rect) {
        let Some(popup) = &self.popup else {
            return;
        };
        if !self.popup_hidden {
            if let Some(color) = popup.behind_color() {
                ui.painter().rect_filled(view, 0.0, color);
            }
            let size = popup.picture.size_vec2() / ui.ctx().pixels_per_point();
            let area = egui::Rect::from_center_size(view.center(), size);
            let response = ui.interact(area, ui.id().with("popup"), egui::Sense::hover());
            popup.show(ui, response, area, "Open form");
            self.popup_area = Some(area);
            self.work_controls(ui, handling::Which::Popup, area);
        }
        let label = if self.popup_hidden {
            "Show form"
        } else {
            "Hide form"
        };
        let corner = egui::Rect::from_min_max(
            egui::pos2(view.right() - 96.0, view.top()),
            egui::pos2(view.right(), view.top() + 24.0),
        );
        if ui.put(corner, egui::Button::new(label)).clicked() {
            self.popup_hidden = !self.popup_hidden;
        }
    }

    /// Draws the whole window.
    pub fn show(&mut self, ui: &mut Ui) {
        self.take_binding(ui);
        // Luanti's camera key
        if !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(self.keys.of(Action::View)))
        {
            self.switch_view();
        }
        self.handle_forms(ui);
        self.steer(ui);
        // set again by what shows a form this frame
        self.popup_area = None;
        self.side_area = None;
        if self.side_open {
            let width = ui.available_width() * 0.36;
            Panel::right("side")
                .default_size(width)
                .show(ui, |ui| self.side(ui));
        }
        let height = ui.available_height() * 0.24;
        Panel::bottom("chat")
            .resizable(true)
            .default_size(height)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Chat");
                    if self.watched.control == Control::Yours {
                        self.say(ui);
                    }
                });
                lines(ui, "chat lines", &self.watched.chat);
            });
        Panel::bottom("position").show(ui, |ui| {
            self.switches(ui);
            self.position_bar(ui);
        });
        CentralPanel::default().show(ui, |ui| {
            // under the words, the world as the bot sees it
            let area = ui.max_rect();
            let scale = ui.ctx().pixels_per_point();
            // the card takes no picture longer than this
            let pixels = |points: f32| (points * scale).round().clamp(0.0, 4096.0) as u32;
            self.view_size = [pixels(area.width()), pixels(area.height())];
            self.view_area = area;
            // under all else, so that what lies over it is clicked first
            let view = ui.interact(area, ui.id().with("view"), egui::Sense::click());
            let free = self.watched.control == Control::Yours && self.pilot.look.is_none();
            let free = free && !self.form_open() && !self.handled;
            if free && view.clicked() && self.hand.held.is_none() {
                self.capture(ui.ctx());
            }
            self.scale = scale;
            self.update_screen(ui.ctx());
            update_picture(ui.ctx(), "popup", &mut self.popup, self.new_popup.take());
            if let Some(id) = self.surface.filter(|_| self.shown) {
                cover(ui, id, area);
            }
            // the player's screen, over the world
            if let Some(overlay) = &self.overlay {
                cover(ui, overlay.id(), area);
            }
            // its chat is where these words are, so while all is well they go
            if self.overlay.is_none() || self.watched.connection != Connection::Playing {
                self.say_how_it_stands(ui);
            }
            if self.link.is_none() {
                self.form(ui);
            }
            if self.watched.control == Control::Yours && self.pilot.look.is_none() {
                ui.label("Click the view to steer (Esc lets go of the mouse)");
            }
            ui.allocate_space(ui.available_size());
            self.show_popup(ui, area);
        });
        self.show_held(ui);
        self.save_options();
    }

    /// Puts a new drawing of the player's screen in the window.
    fn update_screen(&mut self, ctx: &egui::Context) {
        let Some(image) = self.take_screen() else {
            return;
        };
        let size = [image.width() as usize, image.height() as usize];
        let colors = egui::ColorImage::from_rgba_unmultiplied(size, image.bytes());
        let options = egui::TextureOptions::NEAREST;
        match &mut self.overlay {
            Some(overlay) => overlay.set(colors, options),
            None => self.overlay = Some(ctx.load_texture("screen", colors, options)),
        }
        ctx.request_repaint();
    }

    /// The connection, and how far the textures have got.
    fn say_how_it_stands(&self, ui: &mut Ui) {
        ui.label(self.watched.connection.text());
        match &self.pictures {
            Some(Some(pictures)) => {
                let (here, all) = pictures.count();
                ui.label(format!("Textures and models: {here} of {all}"));
            }
            Some(None) => {
                ui.label("The bot keeps no media cache, so there is nothing to draw with");
            }
            None => {}
        }
    }

    /// Where a bot is and what it wants to be told.
    fn form(&mut self, ui: &mut Ui) {
        ui.add_space(16.0);
        let mut submitted = false;
        egui::Grid::new("connect").num_columns(2).show(ui, |ui| {
            for (name, value, secret) in [
                ("Address", &mut self.address, false),
                ("Token", &mut self.token, true),
            ] {
                let label = ui.label(name);
                let field = ui
                    .add(TextEdit::singleline(value).password(secret))
                    .labelled_by(label.id);
                submitted |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.end_row();
            }
        });
        submitted |= ui.button("Connect").clicked();
        if let Some(problem) = &self.problem {
            ui.label(problem);
        }
        if submitted {
            self.connect(ui.ctx());
        }
    }

    /// What the keys that switch have switched, for the one in control.
    fn switches(&self, ui: &mut Ui) {
        if self.watched.control != Control::Yours {
            return;
        }
        let moves = self.pilot.moves;
        let state = |on| if on { "on" } else { "off" };
        // as in Luanti, going through nodes is a way of flying
        let noclip = if moves.noclip && !moves.fly {
            "on, but only while flying"
        } else {
            state(moves.noclip)
        };
        ui.horizontal(|ui| {
            for (name, state) in [
                ("Flying (K)", state(moves.fly)),
                ("Fast (J)", state(moves.fast)),
                ("Noclip (H)", noclip),
            ] {
                ui.label(format!("{name}: {state}"));
                ui.add_space(24.0);
            }
        });
    }

    fn position_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let [x, y, z] = match self.watched.position {
                Some(at) => at.map(|c| format!("{c:.1}")),
                None => ["-", "-", "-"].map(String::from),
            };
            for (axis, value) in [("x", x), ("y", y), ("z", z)] {
                ui.monospace(format!("{axis} {value}"));
                ui.add_space(24.0);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let toggle = if self.side_open {
                    "Hide panel"
                } else {
                    "Show panel"
                };
                if ui.button(toggle).clicked() {
                    self.side_open = !self.side_open;
                }
                if self.link.is_some() && ui.button("Disconnect").clicked() {
                    self.disconnect();
                }
                if ui.button("Switch view (C)").clicked() {
                    self.switch_view();
                }
                ui.label(control_text(self.watched.control));
                match self.watched.control {
                    Control::Free if ui.button("Take control").clicked() => {
                        self.ask(ToBot::Control(true));
                    }
                    Control::Yours if ui.button("Release control").clicked() => {
                        self.ask(ToBot::Control(false));
                    }
                    _ => {}
                }
            });
        });
    }

    fn ask(&mut self, request: ToBot) {
        #[cfg(test)]
        self.asked.push(request.clone());
        if let Some(asker) = &self.asker {
            // a link that is over says so to the thread that reads it
            let _ = asker.ask(&request);
        }
    }

    /// Takes the mouse and the keys to steer the bot with.
    fn capture(&mut self, ctx: &egui::Context) {
        self.to_inventory = false;
        self.hand.clear();
        let player = self.copy.as_ref().map(|copy| copy.session().player());
        self.pilot.look = Some(player.map_or((0.0, 0.0), |p| (p.pitch(), p.yaw())));
        // Windows cannot lock the pointer, so it is kept in the window and
        // put back in the middle
        let grab = if cfg!(windows) {
            egui::CursorGrab::Confined
        } else {
            egui::CursorGrab::Locked
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(grab));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
    }

    /// Gives the mouse and the keys back to the window.
    fn release(&mut self, ctx: &egui::Context) {
        if self.pilot.look.is_none() {
            return;
        }
        if let Some(moves) = self.pilot.let_go() {
            self.ask(ToBot::Move(moves));
        }
        if self.pilot.let_go_of_buttons() {
            self.ask(ToBot::Buttons {
                dig: false,
                place: false,
            });
        }
        let none = egui::CursorGrab::None;
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(none));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
    }

    /// Takes in the mouse and keys of this frame, as far as they steer.
    fn steer(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.watched.control != Control::Yours {
            self.release(&ctx);
            // the bot has let go of them by itself
            self.pilot = Pilot::default();
            return;
        }
        if !ui.input(|i| i.focused) {
            self.release(&ctx);
        }
        let captured = self.pilot.look.is_some();
        if captured && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.release(&ctx);
            return;
        }
        // Luanti's keys for chat and for a command
        let (chat, command) = ui.input(|i| {
            let pressed = |key| i.key_pressed(key);
            let keys = &self.keys;
            (
                pressed(keys.of(Action::Chat)),
                pressed(keys.of(Action::Command)),
            )
        });
        if (chat || command) && (captured || !ctx.egui_wants_keyboard_input()) {
            if command {
                self.line = "/".into();
            }
            self.say_now = true;
            self.recapture = captured;
            self.release(&ctx);
            // the key itself is not part of the line
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            return;
        }
        if !captured {
            return;
        }
        let mouse = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseMoved(by) => Some(*by),
                    _ => None,
                })
                .fold(egui::Vec2::ZERO, |all, by| all + by)
        });
        if let Some((pitch, yaw)) = self.pilot.turn(mouse) {
            self.ask(ToBot::Look { pitch, yaw });
        }
        if let Some(moves) = ui.input(|i| self.pilot.keys(i, &self.keys)) {
            self.ask(ToBot::Move(moves));
        }
        let (holding, size) = self.copy.as_ref().map_or((0, 0), |copy| {
            let session = copy.session();
            let size = u16::try_from(session.hotbar_size()).unwrap_or(0);
            (session.player().wield_index(), size)
        });
        if self.pilot.chosen == Some(holding) {
            self.pilot.chosen = None;
        }
        if let Some(slot) = ui.input(|i| self.pilot.slot(i, holding, size, &self.keys)) {
            self.ask(ToBot::Wield(slot));
        }
        // after the slot, which what is pressed is to be done with
        for (dig, place) in ui.input(|i| self.pilot.buttons(i)) {
            self.ask(ToBot::Buttons { dig, place });
        }
        // no button or field is to take what steers
        ui.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::MouseWheel { .. }
                )
            });
        });
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        if cfg!(windows) && mouse != egui::Vec2::ZERO {
            let middle = self.view_area.center();
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(middle));
        }
    }

    /// The field a line of chat is written in.
    fn say(&mut self, ui: &mut Ui) {
        let label = ui.label("Say");
        let field = ui
            .add(TextEdit::singleline(&mut self.line).desired_width(f32::INFINITY))
            .labelled_by(label.id);
        if std::mem::take(&mut self.say_now) {
            field.request_focus();
        }
        if !field.lost_focus() {
            return;
        }
        let (enter, escape) = ui.input(|i| {
            let pressed = |key| i.key_pressed(key);
            (pressed(egui::Key::Enter), pressed(egui::Key::Escape))
        });
        if enter && !self.line.trim().is_empty() {
            let line = std::mem::take(&mut self.line);
            self.ask(ToBot::Chat(line));
        }
        if (enter || escape) && std::mem::take(&mut self.recapture) {
            self.capture(ui.ctx());
        }
    }

    fn switch_view(&mut self) {
        self.view = match self.view {
            View::FirstPerson => View::ThirdPerson,
            View::ThirdPerson => View::FirstPerson,
        };
    }

    /// X-ray's switch and, while it is on, the nodes to choose from.
    fn xray_options(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.xray_on, "X-ray mode (many servers ban it)");
        if !self.xray_on {
            return;
        }
        ui.label("The world is drawn at full brightness.");
        ui.horizontal(|ui| {
            ui.label(format!("{} chosen", self.xray.nodes.len()));
            if ui.button("Clear").clicked() {
                self.xray.nodes.clear();
            }
        });
        let label = ui.label("Search nodes");
        ui.add(TextEdit::singleline(&mut self.node_search))
            .labelled_by(label.id);
        let defs = self
            .copy
            .as_ref()
            .and_then(|copy| copy.session().node_defs());
        let Some(defs) = defs else {
            ui.label("The bot has not sent the node definitions");
            return;
        };
        let sought = self.node_search.to_lowercase();
        let mut names: Vec<&str> = defs
            .names()
            .map(|(_, name)| name)
            .filter(|name| !["", "air", "ignore"].contains(name))
            .filter(|name| name.to_lowercase().contains(&sought))
            .collect();
        names.sort_unstable();
        let row = ui.spacing().interact_size.y;
        let height = ui.available_height().max(row * 6.0);
        ScrollArea::vertical()
            .id_salt("nodes")
            .max_height(height)
            .show_rows(ui, row, names.len(), |ui, rows| {
                for &name in &names[rows] {
                    let mut chosen = self.xray.nodes.contains(name);
                    if ui.checkbox(&mut chosen, name).changed() {
                        if chosen {
                            self.xray.nodes.insert(name.to_string());
                        } else {
                            self.xray.nodes.remove(name);
                        }
                    }
                }
            });
    }

    fn options(&mut self, ui: &mut Ui) {
        ui.strong("View");
        ui.radio_value(&mut self.view, View::FirstPerson, "First person");
        ui.radio_value(&mut self.view, View::ThirdPerson, "Third person");
        ui.add_space(8.0);
        ui.strong("Lighting");
        ui.radio_value(&mut self.light, Light::Server, "As the server has it");
        ui.radio_value(&mut self.light, Light::Full, "Full brightness");
        ui.add_space(8.0);
        ui.strong("Connection");
        self.connections(ui);
        ui.add_space(8.0);
        self.key_options(ui);
        ui.add_space(8.0);
        self.xray_options(ui);
    }

    /// The keys, each to be changed by clicking it and pressing another.
    fn key_options(&mut self, ui: &mut Ui) {
        egui::CollapsingHeader::new("Keys").show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("keys")
                .max_height(260.0)
                .show(ui, |ui| {
                    for (action, name, ..) in keys::ACTIONS {
                        let text = if self.binding == Some(action) {
                            format!("{name}: press a key, or Esc")
                        } else {
                            format!("{name}: {}", self.keys.of(action).name())
                        };
                        if ui.button(text).clicked() {
                            self.binding = Some(action);
                        }
                    }
                });
            let changed = self.keys.is_changed();
            if ui
                .add_enabled(changed, egui::Button::new("Reset to Luanti's keys"))
                .clicked()
            {
                self.keys = Keys::default();
            }
        });
    }

    /// Takes the key pressed for the action being given one, which then does
    /// nothing else.
    fn take_binding(&mut self, ui: &mut Ui) {
        // the list is gone, and with it what asked for a key
        if self.tab != Tab::Options {
            self.binding = None;
        }
        let Some(action) = self.binding else {
            return;
        };
        let key = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key, pressed: true, ..
                } => Some(*key),
                _ => None,
            })
        });
        if let Some(key) = key {
            self.keys.bind(action, key);
            self.binding = None;
            ui.input_mut(|input| {
                input.events.retain(|event| {
                    !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_))
                });
            });
        }
    }

    /// Who is connected to whom: to be read only. The token and the bot's
    /// password are never shown.
    fn connections(&self, ui: &mut Ui) {
        let to_bot = self.bot_address.as_deref().unwrap_or("not connected");
        ui.label(format!("Viewer to bot: {to_bot}"));
        let joined = self.joined.as_ref();
        let to_server = joined.and_then(|joined| joined.server.as_deref());
        ui.label(format!(
            "Bot to server: {}",
            to_server.unwrap_or("not known")
        ));
        if let Some(joined) = joined {
            ui.label(format!("Player: {}", joined.player_name));
            ui.label(format!("Protocol: {}", joined.protocol));
        }
    }

    fn side(&mut self, ui: &mut Ui) {
        update_held(ui.ctx(), &mut self.held_picture, self.new_held.take());
        update_picture(
            ui.ctx(),
            "side",
            &mut self.side_picture,
            self.new_side.take(),
        );
        // set again below, if a tab with a picture is looked at
        let width = std::mem::take(&mut self.side_width);
        let tabs = self.tabs();
        // a tab that went away leaves the first one
        if !tabs.contains(&self.tab) {
            self.tab = Tab::Inventory;
        }
        let height = ui.available_height() * 0.24;
        Panel::bottom("activity")
            .resizable(true)
            .default_size(height)
            .show(ui, |ui| {
                ui.strong("What the bot is doing");
                lines(ui, "activity lines", &self.watched.activity);
            });
        CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                for tab in tabs {
                    ui.selectable_value(&mut self.tab, tab, tab.name());
                }
            });
            ui.separator();
            // another tab's picture is not this one's
            if self.pictured != self.tab && self.tab != Tab::Options {
                self.pictured = self.tab;
                self.side_picture = None;
                self.new_side = None;
            }
            if self.tab != Tab::Options {
                let scale = ui.ctx().pixels_per_point();
                let pixels = (ui.available_width() * scale).clamp(0.0, 4096.0) as u32;
                // not smaller by a scrollbar's width each time round
                self.side_width = if pixels.abs_diff(width) < 24 && width > 0 {
                    width
                } else {
                    pixels
                };
            }
            match self.tab {
                Tab::Options => {
                    ScrollArea::vertical()
                        .id_salt("options")
                        .auto_shrink(false)
                        .show(ui, |ui| self.options(ui));
                }
                _ if self.side_picture.is_some() => self.show_side_picture(ui),
                _ => {
                    ui.label(self.tab.empty());
                }
            }
        });
    }
}

/// What the command line asks to connect to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Arguments {
    /// The bot's address.
    pub address: Option<String>,
    /// Its token.
    pub token: Option<String>,
    /// The folder media files are kept in, in place of the usual one.
    pub media_cache: Option<PathBuf>,
}

impl Arguments {
    /// Reads `--address`, `--token` and `--media-cache`, each followed by
    /// its value.
    pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut arguments = arguments.into_iter();
        while let Some(name) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match name.as_str() {
                "--address" => parsed.address = Some(value()?),
                "--token" => parsed.token = Some(value()?),
                "--media-cache" => parsed.media_cache = Some(value()?.into()),
                _ => return Err(format!("unknown argument {name}")),
            }
        }
        Ok(parsed)
    }
}

/// Takes in a new picture of what is on the pointer, as [`update_picture`]
/// does a form's.
fn update_held(
    ctx: &egui::Context,
    shown: &mut Option<egui::TextureHandle>,
    new: Option<Option<Drawn>>,
) {
    let Some(drawn) = new else {
        return;
    };
    *shown = drawn.map(|drawn| {
        let image = &drawn.image;
        let size = [image.width() as usize, image.height() as usize];
        let colors = egui::ColorImage::from_rgba_unmultiplied(size, image.bytes());
        ctx.load_texture("held", colors, egui::TextureOptions::NEAREST)
    });
}

/// Puts a new drawing, if there is one, where `shown` is; `Some(None)` takes
/// it down.
fn update_picture(
    ctx: &egui::Context,
    name: &str,
    shown: &mut Option<FormPicture>,
    new: Option<Option<Laid>>,
) {
    let Some(laid) = new else {
        return;
    };
    *shown = laid.map(|laid| {
        let Laid {
            drawn,
            spots,
            ring,
            spec,
        } = laid;
        let image = &drawn.image;
        let size = [image.width() as usize, image.height() as usize];
        let colors = egui::ColorImage::from_rgba_unmultiplied(size, image.bytes());
        let options = egui::TextureOptions::NEAREST;
        let picture = match shown.take() {
            Some(mut shown) => {
                shown.picture.set(colors, options);
                shown.picture
            }
            None => ctx.load_texture(name, colors, options),
        };
        FormPicture {
            picture,
            tips: drawn.tips,
            behind: drawn.behind,
            spots,
            ring,
            window: drawn.window,
            controls: drawn.controls,
            spec,
        }
    });
    ctx.request_repaint();
}

impl FormPicture {
    fn behind_color(&self) -> Option<egui::Color32> {
        let [r, g, b, a] = self.behind?;
        Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
    }

    /// Draws it over `area`, under the name `label`, and says what is under
    /// the pointer.
    fn show(&self, ui: &Ui, response: egui::Response, area: egui::Rect, label: &str) {
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, label));
        cover(ui, self.picture.id(), area);
        let scale = ui.ctx().pixels_per_point();
        let tip = response.hover_pos().and_then(|at| {
            let at = (at - area.min) * scale;
            let (x, y) = (at.x as i32, at.y as i32);
            // what is drawn last is on top
            self.tips.iter().rev().find(|tip| {
                let [left, top, right, bottom] = tip.area;
                (left..right).contains(&x) && (top..bottom).contains(&y)
            })
        });
        if let Some(tip) = tip {
            response.on_hover_text_at_pointer(&tip.text);
        }
    }
}

/// Draws a whole texture over `area`.
fn cover(ui: &Ui, id: egui::TextureId, area: egui::Rect) {
    let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    ui.painter().image(id, area, whole, egui::Color32::WHITE);
}

/// Adds the lines of `text`, dropping the oldest past what is kept.
fn keep(lines: &mut Vec<String>, text: &str) {
    lines.extend(text.lines().map(String::from));
    let over = lines.len().saturating_sub(KEPT);
    lines.drain(..over);
}

/// Lines of text that stay scrolled to the newest.
fn lines(ui: &mut Ui, id: &str, lines: &[String]) {
    ScrollArea::vertical()
        .id_salt(id)
        .stick_to_bottom(true)
        .auto_shrink(false)
        .show(ui, |ui| {
            for line in lines {
                ui.label(line);
            }
        });
}

impl eframe::App for Viewer {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.listen();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Some(state) = frame.wgpu_render_state() {
            self.update_view(ui.ctx(), state);
        }
        self.show(ui);
    }
}

#[cfg(test)]
mod tests {
    use crate::view::REDRAW;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use ferris_luanti::media_cache::sha1_of;
    use ferris_luanti::media_cache::{DirMediaCache, MediaCache};
    use ferris_luanti::proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};
    use ferris_luanti::proto::inventory::{InventoryAction, InventoryLocation};
    use ferris_luanti::proto::map::{MapBlock, Node};
    use ferris_luanti::proto::message::ToClient;
    use ferris_luanti::proto::message::{AddedObject, ObjectMessage};
    use ferris_luanti::proto::nodemeta::NodeMetadata;
    use ferris_luanti::proto::object::{
        ACTIVEOBJECT_TYPE_GENERIC, ObjectCommand, ObjectInit, ObjectProperties, PositionUpdate,
    };
    use ferris_luanti::proto::wire::V3f;
    use ferris_luanti::viewer::link::Dig;
    use ferris_luanti::viewer::link::{Hello, Menu, Moves, ToBot};
    use ferris_luanti::viewer::seal;
    use ferris_luanti::viewer::{Options, Viewers};
    use ferris_luanti_render::image::Image;
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::testing::{card, read};

    fn window(viewer: Viewer) -> Harness<'static, Viewer> {
        // pictures come from other threads, so it may repaint for a while
        let mut harness = Harness::builder()
            .with_max_steps(100)
            .build_ui_state(|ui, viewer: &mut Viewer| viewer.show(ui), viewer);
        harness.set_size(egui::vec2(1280.0, 800.0));
        harness.run();
        harness
    }

    fn click(harness: &mut Harness<'_, Viewer>, label: &str) {
        // a panel that has just grown is in its place a frame later
        harness.step();
        harness.get_by_label(label).click();
        // pictures from the other threads may keep it repainting a while
        harness.run_steps(4);
    }

    #[test]
    fn without_a_bot_the_whole_layout_is_there_and_says_so() {
        let harness = window(Viewer::default());
        for text in [
            "No bot connected",
            "x -",
            "y -",
            "z -",
            "👁 Watch only",
            "Chat",
            "What the bot is doing",
            "Inv",
            "Options",
            "No inventory yet",
        ] {
            assert!(harness.query_by_label(text).is_some(), "{text}");
        }
        // only where the game has them
        assert!(harness.query_by_label("Armor").is_none());
        assert!(harness.query_by_label("Ender").is_none());
    }

    fn shows(harness: &Harness<'_, Viewer>, text: &str) -> bool {
        harness.query_by_label_contains(text).is_some()
    }

    /// Runs the window until it shows `text`.
    #[track_caller]
    fn wait_for(harness: &mut Harness<'_, Viewer>, text: &str) {
        for _ in 0..500 {
            harness.state_mut().listen();
            harness.run();
            if shows(harness, text) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never showed {text}");
    }

    fn message(message: ToClient) -> Vec<u8> {
        message.encode().unwrap()
    }

    fn said(name: &str, text: &str) -> ToClient {
        ToClient::ChatMessage {
            kind: ChatKind::Normal,
            sender: name.into(),
            message: text.into(),
            timestamp: 0,
        }
    }

    #[test]
    fn what_a_bot_sends_is_shown() {
        let mut viewer = Viewer::default();
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        viewer.hear(ToViewer::Message(message(said("bob", "before"))));
        viewer.hear(ToViewer::Payload(message(said("bob", "\x1b(c@red)after"))));
        viewer.hear(ToViewer::Player {
            position: [1.0, 2.0, 3.0],
            pitch: 0.0,
            yaw: 0.0,
            wield_index: 0,
            noclip: false,
        });
        viewer.hear(ToViewer::Status(Status::Playing));
        viewer.hear(ToViewer::Activity("Mining".into()));
        let mut harness = window(viewer);
        for text in [
            "<bob> before",
            "<bob> after",
            "x 1.0",
            "z 3.0",
            "Playing",
            "Mining",
        ] {
            assert!(shows(&harness, text), "{text}");
        }
        // a new copy starts over, but keeps what the program said
        harness.state_mut().hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        harness.run();
        assert!(!shows(&harness, "<bob> before"));
        assert!(shows(&harness, "x -"));
        assert!(shows(&harness, "Mining"));
        for (status, text) in [
            (Status::Connecting, "Connecting"),
            (Status::Reconnecting, "Reconnecting"),
            (Status::Died, "Died"),
            (Status::Denied("flying".into()), "Kicked: flying"),
            (Status::Closed, "The bot's connection is closed"),
        ] {
            harness.state_mut().hear(ToViewer::Status(status));
            harness.run();
            assert!(shows(&harness, text), "{text}");
        }
    }

    #[test]
    fn the_form_connects_to_a_bot_and_a_lost_bot_brings_it_back() {
        let viewers = Viewers::listen(Options::default()).unwrap();
        viewers.activity("Waiting");
        let mut harness = window(Viewer::default());
        for text in ["Address", "Token", "Connect"] {
            assert!(shows(&harness, text), "{text}");
        }
        harness.state_mut().start(
            Arguments {
                address: Some(viewers.address().to_string()),
                ..Arguments::default()
            },
            &egui::Context::default(),
        );
        // with no token it waits for one
        harness.run();
        assert!(shows(&harness, "Connect"));
        harness.state_mut().token = viewers.token().into();
        click(&mut harness, "Connect");
        wait_for(&mut harness, "Waiting");
        assert!(shows(&harness, "Disconnect"));
        assert!(harness.query_by_label("Connect").is_none());
        drop(viewers);
        wait_for(&mut harness, "Lost the link to the bot");
        assert!(shows(&harness, "Connect"));
    }

    #[test]
    fn a_refusal_and_an_address_nobody_is_at_are_said() {
        let viewers = Viewers::listen(Options::default()).unwrap();
        let mut harness = window(Viewer::default());
        harness.state_mut().start(
            Arguments {
                address: Some(viewers.address().to_string()),
                token: Some("guess".into()),
                ..Arguments::default()
            },
            &egui::Context::default(),
        );
        wait_for(&mut harness, "wrong token");
        harness.state_mut().start(
            Arguments {
                address: Some("not an address".into()),
                token: Some("guess".into()),
                ..Arguments::default()
            },
            &egui::Context::default(),
        );
        wait_for(&mut harness, "Could not connect");
    }

    #[test]
    fn the_command_line_takes_an_address_and_a_token() {
        let parse = |words: &[&str]| Arguments::parse(words.iter().map(|w| w.to_string()));
        assert_eq!(parse(&[]), Ok(Arguments::default()));
        assert_eq!(
            parse(&["--token", "abc", "--address", "127.0.0.1:5"]),
            Ok(Arguments {
                address: Some("127.0.0.1:5".into()),
                token: Some("abc".into()),
                media_cache: None,
            })
        );
        let kept = parse(&["--media-cache", "somewhere"]).unwrap();
        assert_eq!(kept.media_cache, Some("somewhere".into()));
        assert!(parse(&["--token"]).is_err());
        assert!(parse(&["--colour", "red"]).is_err());
    }

    /// A bot made up of the link's frames: it takes one viewer, tells it the
    /// files and hands back what `answers` gives for each hash it is asked.
    /// Returns where it is and, once the viewer has gone, what was asked.
    fn bot_with_media(
        files: Option<Vec<(String, [u8; 20])>>,
        answers: fn([u8; 20]) -> Vec<u8>,
    ) -> (String, std::thread::JoinHandle<Vec<[u8; 20]>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let asked = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let keys = seal::answer(&mut &stream, &mut &stream, "any")
                .unwrap()
                .unwrap();
            let (mut from, mut stream) = keys.split(&stream, &stream);
            Hello::read(&mut from).unwrap();
            let welcome = ToViewer::Welcome {
                player_name: "ada".into(),
                protocol: 51,
                server: None,
            };
            welcome.write(&mut stream).unwrap();
            ToViewer::Media(files).write(&mut stream).unwrap();
            let mut asked = Vec::new();
            while let Ok(ToBot::Want(wanted)) = ToBot::read(&mut from) {
                for sha1 in wanted {
                    asked.push(sha1);
                    let data = answers(sha1);
                    ToViewer::File { sha1, data }.write(&mut stream).unwrap();
                }
            }
            asked
        });
        (address, asked)
    }

    /// An empty folder of this test's own.
    fn folder(name: &str) -> PathBuf {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        std::env::temp_dir().join(format!("ferris-luanti-viewer-{name}-{nanos}"))
    }

    fn connect_to(address: &str, folder: &Path) -> Harness<'static, Viewer> {
        let mut harness = window(Viewer::default());
        harness.state_mut().start(
            Arguments {
                address: Some(address.into()),
                token: Some("any".into()),
                media_cache: Some(folder.into()),
            },
            &egui::Context::default(),
        );
        harness
    }

    #[test]
    fn the_textures_and_models_that_are_lacking_are_fetched_and_kept() {
        let folder = folder("fetch");
        let files = |names: &[&str]| {
            let files = names
                .iter()
                .map(|name| (name.to_string(), sha1_of(name.as_bytes())));
            Some(files.collect())
        };
        // a file's contents are its name here
        let honest: fn([u8; 20]) -> Vec<u8> = |sha1| {
            ["a.png", "m.B3D", "new.jpg"]
                .into_iter()
                .find(|name| sha1_of(name.as_bytes()) == sha1)
                .map_or(b"not what was asked".to_vec(), |name| name.into())
        };
        // the sounds are not wanted, and one file comes damaged
        let (address, asked) =
            bot_with_media(files(&["a.png", "m.B3D", "s.ogg", "bad.png"]), honest);
        let mut harness = connect_to(&address, &folder);
        wait_for(&mut harness, "Textures and models: 2 of 3");
        assert_eq!(harness.state().media("a.png"), Some(b"a.png".to_vec()));
        assert_eq!(harness.state().media("bad.png"), None);
        assert_eq!(harness.state().media("s.ogg"), None);
        drop(harness);
        assert_eq!(asked.join().unwrap().len(), 3);

        // what was kept is not asked for again
        let (address, asked) = bot_with_media(files(&["a.png", "m.B3D", "new.jpg"]), honest);
        let mut harness = connect_to(&address, &folder);
        wait_for(&mut harness, "Textures and models: 3 of 3");
        drop(harness);
        assert_eq!(asked.join().unwrap(), [sha1_of(b"new.jpg")]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_bot_with_no_media_cache_is_said_to_have_nothing_to_draw_with() {
        let folder = folder("none");
        let (address, asked) = bot_with_media(None, |_| Vec::new());
        let mut harness = connect_to(&address, &folder);
        wait_for(&mut harness, "The bot keeps no media cache");
        drop(harness);
        assert!(asked.join().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_world_is_drawn_from_the_bots_eyes() {
        let Some((device, queue)) = card() else {
            eprintln!("no graphics card to test with: skipped");
            return;
        };
        let mut painter = Painter::new(&device, &queue);
        let folder = folder("world");
        let red = Image::new(1, 1, [255, 0, 0, 255]).to_png();
        let cache = DirMediaCache::new(&folder).unwrap();
        cache.put(&sha1_of(&red), &red);

        let mut viewer = Viewer {
            view_size: [80, 50],
            ..Viewer::default()
        };
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        for message in cube_ahead() {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        // nothing to draw with yet
        assert!(viewer.draw_world(&mut painter).is_none());
        let listed = vec![("red.png".to_string(), sha1_of(&red))];
        viewer.take_pictures(Some(Pictures::new(cache, listed)));

        let mut wait = |viewer: &mut Viewer| {
            for _ in 0..500 {
                if let Some(picture) = viewer.draw_world(&mut painter) {
                    return picture;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no picture");
        };
        let picture = wait(&mut viewer);
        assert_eq!((picture.width(), picture.height()), (80, 50));
        let pixels = read(&device, &queue, &picture);
        let pixel = |x: usize, y: usize| &pixels[(y * 80 + x) * 4..][..3];
        let middle = pixel(40, 25);
        assert!(middle[0] > 100 && middle[1] == 0, "{middle:?}");
        let corner = pixel(2, 2);
        assert!(corner[2] > corner[0], "the sky: {corner:?}");
        // drawn again only when something changes, such as the window's size
        std::thread::sleep(REDRAW * 2);
        let mut other = Painter::new(&device, &queue);
        assert!(viewer.draw_world(&mut other).is_none());
        viewer.view_size = [40, 30];
        let smaller = viewer.draw_world(&mut other).unwrap();
        assert_eq!((smaller.width(), smaller.height()), (40, 30));
        viewer.view_size = [80, 50];
        let _ = wait(&mut viewer);
        viewer.hear(ToViewer::Player {
            position: [0.0, 0.0, 0.0],
            pitch: 0.0,
            yaw: 180.0,
            wield_index: 0,
            noclip: false,
        });
        let mut turned = wait(&mut viewer);
        while viewer.in_motion {
            std::thread::sleep(Duration::from_millis(10));
            if let Some(picture) = viewer.draw_world(&mut painter) {
                turned = picture;
            }
        }
        let pixels = read(&device, &queue, &turned);
        assert!(pixels[(25 * 80 + 40) * 4] < pixels[(25 * 80 + 40) * 4 + 2]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_view_and_what_is_in_it_glide_from_place_to_place() {
        let Some((device, queue)) = card() else {
            eprintln!("no graphics card to test with: skipped");
            return;
        };
        let folder = folder("glide");
        let mut viewer = placed(&folder);
        let mut painter = Painter::new(&device, &queue);
        for _ in 0..500 {
            if viewer.draw_world(&mut painter).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // a node to the side, for the bot and the cube
        viewer.hear(ToViewer::Player {
            position: [1.0, 0.0, 0.0],
            pitch: 0.0,
            yaw: 0.0,
            wield_index: 0,
            noclip: false,
        });
        let update = ObjectCommand::UpdatePosition(PositionUpdate {
            position: V3f {
                x: 10.0,
                y: 16.0,
                z: 20.0,
            },
            velocity: V3f::default(),
            acceleration: V3f::default(),
            rotation: V3f::default(),
            interpolate: true,
            is_end: false,
            update_interval: 0.1,
        });
        let moved = ToClient::ActiveObjectMessages(vec![ObjectMessage {
            id: 2,
            data: update.encode(),
        }]);
        viewer.hear(ToViewer::Message(moved.encode().unwrap()));
        let mut seen = Vec::new();
        for _ in 0..500 {
            // moved on but not painted: a slow frame would pass over the way
            viewer.receive();
            viewer.move_on();
            let (camera, mesh) = viewer.moving.as_ref().unwrap();
            // without the lines around what is pointed at
            let of_cube = mesh
                .faces
                .iter()
                .filter(|face| !mesh.textures[face.texture].name.starts_with("[fill"));
            let corners: Vec<_> = of_cube.flat_map(|face| face.corners).collect();
            let cube = corners.iter().map(|c| c.position.x).sum::<f32>() / corners.len() as f32;
            seen.push((camera.position.x, cube));
            if !viewer.in_motion {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let on_the_way = |x: f32| x > 0.05 && x < 0.95;
        assert!(
            seen.iter().any(|&(camera, _)| on_the_way(camera)),
            "{seen:?}"
        );
        assert!(seen.iter().any(|&(_, cube)| on_the_way(cube)), "{seen:?}");
        assert_eq!(seen.last(), Some(&(1.0, 1.0)));
        // and then it is left alone
        std::thread::sleep(REDRAW * 2);
        viewer.draw_world(&mut painter);
        assert!(viewer.draw_world(&mut painter).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_players_screen_is_drawn_to_lie_over_the_world() {
        let folder = folder("screen");
        let mut viewer = Viewer {
            view_size: [200, 120],
            ..Viewer::default()
        };
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        for message in cube_ahead() {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        viewer.take_pictures(Some(Pictures::new(
            DirMediaCache::new(&folder).unwrap(),
            Vec::new(),
        )));

        let wait = |viewer: &mut Viewer| {
            for _ in 0..500 {
                if let Some(screen) = viewer.take_screen() {
                    return screen;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no screen");
        };
        let screen = wait(&mut viewer);
        assert_eq!((screen.width(), screen.height()), (200, 120));
        // the crosshair, and nothing where there is no part of the screen
        assert_eq!(screen.pixel(100, 60), Some([255; 4]));
        assert_eq!(screen.pixel(150, 5), Some([0; 4]));
        // each one once
        assert!(viewer.take_screen().is_none());
        // a new size has it drawn anew
        viewer.view_size = [100, 60];
        let smaller = wait(&mut viewer);
        assert_eq!((smaller.width(), smaller.height()), (100, 60));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_players_screen_takes_the_place_of_the_words_while_it_plays() {
        let folder = folder("overlay");
        let mut harness = window(Viewer::default());
        let viewer = harness.state_mut();
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        viewer.hear(ToViewer::Status(Status::Playing));
        for message in cube_ahead() {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        viewer.take_pictures(Some(Pictures::new(
            DirMediaCache::new(&folder).unwrap(),
            Vec::new(),
        )));
        harness.run();
        for _ in 0..500 {
            if harness.state().overlay.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            harness.run();
        }
        let viewer = harness.state();
        let overlay = viewer.overlay.as_ref().unwrap();
        // one pixel of it to one of the window's
        assert_eq!(overlay.size().map(|n| n as u32), viewer.view_size);
        assert!(!shows(&harness, "Playing"));
        assert!(!shows(&harness, "Textures and models"));
        // what else the bot is, is still said
        harness.state_mut().hear(ToViewer::Status(Status::Died));
        harness.run();
        assert!(shows(&harness, "Died"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_view_is_switched_by_a_button_a_key_or_the_options() {
        let mut harness = window(Viewer::default());
        assert_eq!(harness.state().view, View::FirstPerson);
        click(&mut harness, "Switch view (C)");
        assert_eq!(harness.state().view, View::ThirdPerson);
        harness.key_press(egui::Key::C);
        harness.run();
        assert_eq!(harness.state().view, View::FirstPerson);
        click(&mut harness, "Options");
        click(&mut harness, "Third person");
        assert_eq!(harness.state().view, View::ThirdPerson);
        // a C typed into a field is a letter
        harness.get_by_label("Address").focus();
        harness.run();
        harness.key_press(egui::Key::C);
        harness.run();
        assert_eq!(harness.state().view, View::ThirdPerson);
    }

    #[test]
    fn in_third_person_the_world_is_seen_from_behind() {
        let folder = folder("behind");
        let mut viewer = placed(&folder);
        // the world is built apart from the screen, and may come later
        let seen_from = |viewer: &mut Viewer, wanted: fn(f32) -> bool| {
            for _ in 0..500 {
                viewer.take_screen();
                let built = viewer.built.as_ref();
                if built.is_some_and(|built| wanted(built.scene.camera.position.z)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("never seen from there");
        };
        seen_from(&mut viewer, |z| z == 0.0);
        viewer.view = View::ThirdPerson;
        seen_from(&mut viewer, |z| z < 0.0);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_world_is_lit_as_the_server_has_it_or_fully() {
        let folder = folder("light");
        let mut viewer = placed(&folder);
        let midnight = ToClient::TimeOfDay {
            time: 0,
            speed: 0.0,
        };
        viewer.hear(ToViewer::Message(midnight.encode().unwrap()));
        // scenes built before the latest change may come first
        let wait_for_sky = |viewer: &mut Viewer, fits: fn(u8) -> bool| {
            for _ in 0..500 {
                viewer.take_screen();
                if viewer
                    .built
                    .as_ref()
                    .is_some_and(|built| fits(built.scene.sky[2]))
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no such sky");
        };
        wait_for_sky(&mut viewer, |blue| blue < 100);
        let mut harness = window(viewer);
        click(&mut harness, "Options");
        click(&mut harness, "Full brightness");
        assert_eq!(harness.state().light, Light::Full);
        wait_for_sky(harness.state_mut(), |blue| blue > 200);
        click(&mut harness, "As the server has it");
        assert_eq!(harness.state().light, Light::Server);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_options_say_what_is_connected_to_what() {
        let viewer = Viewer {
            token: "s3cret".into(),
            ..Viewer::default()
        };
        let mut harness = window(viewer);
        click(&mut harness, "Options");
        assert!(shows(&harness, "Viewer to bot: not connected"));
        assert!(shows(&harness, "Bot to server: not known"));
        let viewer = harness.state_mut();
        viewer.bot_address = Some("127.0.0.1:4000".into());
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: Some("10.0.0.7:30000".into()),
        });
        harness.run();
        for text in [
            "Viewer to bot: 127.0.0.1:4000",
            "Bot to server: 10.0.0.7:30000",
            "Player: ada",
            "Protocol: 51",
        ] {
            assert!(shows(&harness, text), "{text}");
        }
        assert!(!shows(&harness, "s3cret"));
    }

    #[test]
    fn x_ray_leaves_out_the_chosen_nodes_at_full_brightness() {
        let folder = folder("xray");
        let mut viewer = placed(&folder);
        let mut lone = MapBlock::filled(Node::new(CONTENT_AIR));
        lone.set_node(V3s16 { x: 5, y: 5, z: 5 }, Node::new(CONTENT_UNKNOWN));
        let block = ToClient::BlockData {
            pos: V3s16 { x: 0, y: 0, z: 0 },
            data: lone.encode_network(),
        };
        viewer.hear(ToViewer::Message(block.encode().unwrap()));
        // a node that is always defined
        viewer.xray.nodes.insert("unknown".into());
        // the node's sides, and then none: the cube moves, so it is not of
        // the world
        let faces = |viewer: &Viewer| {
            viewer
                .built
                .as_ref()
                .map_or(0, |built| built.scene.mesh.faces.len())
        };
        for _ in 0..500 {
            viewer.take_screen();
            if faces(&viewer) == 6 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // chosen, but X-ray is off
        assert_eq!(faces(&viewer), 6);
        let mut harness = window(viewer);
        click(&mut harness, "Options");
        click(&mut harness, "X-ray mode (many servers ban it)");
        assert!(shows(&harness, "1 chosen"));
        for _ in 0..500 {
            harness.state_mut().take_screen();
            if faces(harness.state()) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(faces(harness.state()), 0);
        let told = harness.state().told.as_ref().unwrap();
        assert_eq!(told.light, Light::Full);
        click(&mut harness, "Clear");
        assert!(harness.state().xray.nodes.is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_options_are_kept_but_x_ray_starts_off() {
        let folder = folder("options");
        let file = folder.join("kept").join("viewer.txt");
        let mut viewer = Viewer::default();
        viewer.keep_options_in(file.clone());
        // a file that is not there yet is no trouble
        assert_eq!(viewer.view, View::FirstPerson);
        viewer.xray.nodes.insert("default:stone".into());
        let mut harness = window(viewer);
        click(&mut harness, "Options");
        click(&mut harness, "Third person");
        click(&mut harness, "Full brightness");
        click(&mut harness, "X-ray mode (many servers ban it)");

        let mut next = Viewer::default();
        next.keep_options_in(file.clone());
        assert_eq!(next.view, View::ThirdPerson);
        assert_eq!(next.light, Light::Full);
        assert!(next.xray.nodes.contains("default:stone"));
        assert!(!next.xray_on);

        std::fs::write(&file, "nonsense\nview=sideways\n").unwrap();
        let mut spoiled = Viewer::default();
        spoiled.keep_options_in(file);
        assert_eq!(spoiled.view, View::FirstPerson);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_inventory_screen_is_in_its_tab_and_says_what_is_in_a_slot() {
        let folder = folder("inventory");
        let mut viewer = placed(&folder);
        let form = "formspec_version[4]size[4,2]list[current_player;main;0,0;4,2;]";
        let messages = [
            ToClient::InventoryFormspec(form.into()),
            ToClient::Inventory {
                data: b"List main 8\nWidth 0\nItem mod:thing 5\nEmpty\nEmpty\nEmpty\n\
                        Empty\nEmpty\nEmpty\nEmpty\nEndInventoryList\nEndInventory\n"
                    .to_vec(),
                skip_wield_anim: false,
            },
        ];
        for message in messages {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        let mut harness = window(viewer);
        for _ in 0..500 {
            if harness.state().side_picture.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            harness.run();
        }
        harness.run();
        let shown = harness.state().side_picture.as_ref().unwrap();
        // the list reaches past the window, and all of it is as wide as the
        // tab at most, with whole pixels to the slot
        let [width, height] = shown.picture.size();
        let slot = height / 9 * 4;
        assert_eq!([width, height], [slot * 19 / 4, slot * 9 / 4]);
        assert!(width > 100, "{width}");
        assert!(width <= harness.state().side_width as usize, "{width}");
        assert!(!shows(&harness, "No inventory yet"));
        assert_eq!(shown.tips.len(), 1);

        let at = harness.get_by_label("Inventory screen").rect();
        harness.hover_at(at.min + egui::vec2(10.0, 10.0));
        for _ in 0..10 {
            harness.step();
        }
        assert!(shows(&harness, "mod:thing"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Runs the window until `done` says so.
    #[track_caller]
    fn wait_until(harness: &mut Harness<'_, Viewer>, done: fn(&Viewer) -> bool) {
        for _ in 0..500 {
            if done(harness.state()) {
                harness.run();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            harness.run();
        }
        panic!("never done");
    }

    fn hover(harness: &mut Harness<'_, Viewer>, label: &str) {
        let at = harness.get_by_label(label).rect();
        harness.hover_at(at.min + egui::vec2(10.0, 10.0));
        for _ in 0..10 {
            harness.step();
        }
    }

    const ONE_SLOT: &str = "formspec_version[4]size[1,1]list[current_player;main;0,0;1,1;]";

    #[test]
    fn a_form_the_bot_has_open_is_over_the_view_until_closed_or_hidden() {
        let folder = folder("popup");
        let mut viewer = placed(&folder);
        viewer.hear(ToViewer::Message(message(ToClient::Inventory {
            data: b"List main 1\nWidth 0\nItem mod:thing 5\nEndInventoryList\nEndInventory\n"
                .to_vec(),
            skip_wield_anim: false,
        })));
        let open = ToViewer::Form(Some(Menu::Server {
            formname: "chest".into(),
            formspec: ONE_SLOT.into(),
        }));
        viewer.hear(open.clone());
        let mut harness = window(viewer);
        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        hover(&mut harness, "Open form");
        assert!(shows(&harness, "mod:thing"));

        click(&mut harness, "Hide form");
        assert!(harness.query_by_label("Open form").is_none());
        click(&mut harness, "Show form");
        assert!(harness.query_by_label("Open form").is_some());

        harness.state_mut().hear(ToViewer::Form(None));
        harness.run();
        assert!(harness.query_by_label("Open form").is_none());
        assert!(harness.query_by_label("Hide form").is_none());

        // hiding one form does not hide the next
        harness.state_mut().hear(open.clone());
        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        click(&mut harness, "Hide form");
        harness.state_mut().hear(open);
        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        assert!(harness.query_by_label("Open form").is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_nodes_own_form_shows_what_is_in_the_node() {
        let folder = folder("node-form");
        let mut viewer = placed(&folder);
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        let mut meta = NodeMetadata::default();
        meta.fields.insert(
            "formspec".into(),
            b"formspec_version[4]size[1,1]list[context;src;0,0;1,1;]".to_vec(),
        );
        meta.inventory
            .update(b"List src 1\nWidth 0\nItem mod:coal 2\nEndInventoryList\nEndInventory\n")
            .unwrap();
        block.set_metadata(V3s16 { x: 1, y: 2, z: 3 }, meta);
        viewer.hear(ToViewer::Message(message(ToClient::BlockData {
            pos: V3s16 { x: 4, y: 0, z: 0 },
            data: block.encode_network(),
        })));
        viewer.hear(ToViewer::Form(Some(Menu::Node {
            position: [65, 2, 3],
        })));
        let mut harness = window(viewer);
        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        hover(&mut harness, "Open form");
        assert!(shows(&harness, "mod:coal"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn list(name: &str, items: &[&str]) -> Vec<u8> {
        let mut text = format!("List {name} {}\nWidth 0\n", items.len());
        for item in items {
            match *item {
                "" => text.push_str("Empty\n"),
                item => text.push_str(&format!("Item {item}\n")),
            }
        }
        text.push_str("EndInventoryList\nEndInventory\n");
        text.into_bytes()
    }

    fn holds(data: Vec<u8>) -> ToViewer {
        ToViewer::Message(message(ToClient::Inventory {
            data,
            skip_wield_anim: false,
        }))
    }

    #[test]
    fn armor_in_a_list_of_its_own_has_a_tab_with_the_model() {
        let folder = folder("armor");
        let red = Image::new(1, 1, [255, 0, 0, 255]).to_png();
        // a square that faces whoever looks from the front
        let square = b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\n\
            vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\n\
            f 1/1/1 2/2/1 3/3/1 4/4/1\n";
        let cache = DirMediaCache::new(&folder).unwrap();
        cache.put(&sha1_of(&red), &red);
        cache.put(&sha1_of(square), square);
        let listed = vec![
            ("red.png".to_string(), sha1_of(&red)),
            ("square.obj".to_string(), sha1_of(square)),
        ];
        let mut viewer = placed(&folder);
        viewer.take_pictures(Some(Pictures::new(cache, listed)));
        assert!(!viewer.tabs().contains(&Tab::Armor));
        // the bot's own object, as the server dresses it
        let init = ObjectInit {
            name: "ada".into(),
            is_player: true,
            id: 7,
            position: V3f::default(),
            rotation: V3f::default(),
            hp: 20,
            messages: Vec::new(),
        };
        let dressed = ObjectCommand::SetProperties(Box::new(ObjectProperties {
            visual: "mesh".into(),
            mesh: "square.obj".into(),
            textures: vec!["red.png".into()],
            ..ObjectProperties::default()
        }));
        for message in [
            ToClient::ActiveObjectRemoveAdd {
                removed: Vec::new(),
                added: vec![AddedObject {
                    id: 7,
                    kind: ACTIVEOBJECT_TYPE_GENERIC,
                    init: init.encode().unwrap(),
                }],
            },
            ToClient::ActiveObjectMessages(vec![ObjectMessage {
                id: 7,
                data: dressed.encode(),
            }]),
            ToClient::DetachedInventory {
                name: "ada_armor".into(),
                data: Some(list("armor", &["mod:helmet", "", "", "", "", ""])),
            },
        ] {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        let mut harness = window(viewer);
        click(&mut harness, "Armor");
        wait_until(&mut harness, |viewer| viewer.side_picture.is_some());
        let shown = harness.state().side_picture.as_ref().unwrap();
        assert_eq!(shown.tips.len(), 1);
        assert!(shown.tips[0].text.contains("mod:helmet"));
        // the model is on the left
        let [left, _, _, _] = shown.tips[0].area;
        assert!(left > shown.picture.size()[0] as i32 / 3, "{left}");
        assert!(harness.query_by_label("Worn armor").is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn armor_and_an_ender_chest_in_the_players_lists_have_tabs() {
        let folder = folder("lists");
        let mut viewer = placed(&folder);
        let mut data = list("armor", &["", "mod:helmet", "", "", ""]);
        // two lists make one inventory
        data.truncate(data.len() - "EndInventory\n".len());
        data.extend(list("enderchest", &["", "mod:pearl 3"]));
        viewer.hear(holds(data));
        assert_eq!(
            viewer.tabs(),
            [Tab::Inventory, Tab::Armor, Tab::Ender, Tab::Options]
        );
        let mut harness = window(viewer);
        click(&mut harness, "Armor");
        wait_until(&mut harness, |viewer| viewer.side_picture.is_some());
        let [left, top, ..] = harness.state().side_picture.as_ref().unwrap().tips[0].area;
        let at = harness.get_by_label("Worn armor").rect().min;
        harness.hover_at(at + egui::vec2(left as f32 + 4.0, top as f32 + 4.0));
        for _ in 0..10 {
            harness.step();
        }
        assert!(shows(&harness, "mod:helmet"));
        click(&mut harness, "Ender");
        // not the armor's picture while the chest's is being drawn
        wait_until(&mut harness, |viewer| viewer.side_picture.is_some());
        assert!(harness.query_by_label("Worn armor").is_none());
        let shown = harness.state().side_picture.as_ref().unwrap();
        assert!(shown.tips[0].text.contains("mod:pearl"));
        assert!(harness.query_by_label("Ender chest").is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The middle of a slot of the tab's picture, in the window.
    fn slot_at(harness: &Harness<'_, Viewer>, index: u32) -> egui::Pos2 {
        let viewer = harness.state();
        let shown = viewer.side_picture.as_ref().unwrap();
        let spot = shown.spots.iter().find(|(_, spot)| spot.index == index);
        let [left, top, right, bottom] = spot.unwrap().0;
        let middle = egui::vec2((left + right) as f32, (top + bottom) as f32) / 2.0;
        viewer.side_area.unwrap().min + middle / harness.ctx.pixels_per_point()
    }

    fn click_at(harness: &mut Harness<'_, Viewer>, at: egui::Pos2) {
        harness.hover_at(at);
        harness.step();
        harness.drag_at(at);
        harness.step();
        harness.drop_at(at);
        harness.step();
    }

    #[test]
    fn items_are_moved_by_clicking_slots_once_i_opens_the_inventory() {
        let folder = folder("moving");
        let mut viewer = placed(&folder);
        viewer.hear(holds(list("main", &["mod:thing 5", ""])));
        let screen = ToClient::InventoryFormspec(
            "formspec_version[4]size[4,2]list[current_player;main;0.5,0.5;2,1;]".into(),
        );
        viewer.hear(ToViewer::Message(screen.encode().unwrap()));
        viewer.hear(ToViewer::Control(Control::Yours));
        let mut harness = window(viewer);
        harness.state_mut().pilot.look = Some((0.0, 0.0));
        press(&mut harness, egui::Key::I);
        assert_eq!(harness.state().pilot.look, None);
        wait_until(&mut harness, |viewer| {
            viewer.side_picture.is_some() && viewer.side_area.is_some()
        });
        harness.state_mut().asked.clear();
        let (first, second) = (slot_at(&harness, 0), slot_at(&harness, 1));
        click_at(&mut harness, first);
        assert!(harness.state().hand.held.is_some());
        assert_eq!(asked(&mut harness), []);
        click_at(&mut harness, second);
        let moved = InventoryAction::Move {
            count: 5,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".into(),
            from_index: 0,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".into(),
            to_index: 1,
        };
        assert_eq!(asked(&mut harness), [ToBot::Inventory(moved)]);
        // and I goes back to steering
        press(&mut harness, egui::Key::I);
        assert!(harness.state().pilot.look.is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The middle of the named part of the form over the view, in the window.
    #[track_caller]
    fn part_at(harness: &Harness<'_, Viewer>, name: &str) -> egui::Pos2 {
        let viewer = harness.state();
        let shown = viewer.popup.as_ref().unwrap();
        let part = shown.controls.iter().find(|part| part.name == name);
        let [left, top, right, bottom] = part.unwrap().area;
        let middle = egui::vec2((left + right) as f32, (top + bottom) as f32) / 2.0;
        viewer.popup_area.unwrap().min + middle / harness.ctx.pixels_per_point()
    }

    /// The fields of the one answer asked for since last looked.
    #[track_caller]
    fn answered(harness: &mut Harness<'_, Viewer>) -> Vec<(String, String)> {
        match asked(harness).as_slice() {
            [ToBot::Answer { fields, .. }] => {
                let mut fields: Vec<_> = fields.fields.clone().into_iter().collect();
                fields.sort();
                fields
            }
            other => panic!("not one answer: {other:?}"),
        }
    }

    const SIGN: &str = "formspec_version[4]size[8,8]field[1,1;4,1;word;;]\
        checkbox[1,3;sure;Sure;false]dropdown[1,4;3;kind;a,b;1]\
        scrollbar[1,5.5;4,0.5;horizontal;bar;0]button[1,6.5;2,1;ok;OK]";

    fn viewer_form_again(harness: &mut Harness<'_, Viewer>) {
        harness.state_mut().hear(ToViewer::Form(Some(Menu::Server {
            formname: "sign".into(),
            formspec: SIGN.into(),
        })));
        wait_until(harness, |viewer| {
            viewer.popup.is_some() && viewer.popup_area.is_some()
        });
    }

    #[test]
    fn a_form_is_filled_in_and_answered_by_the_one_in_control() {
        let folder = folder("answering");
        let mut viewer = placed(&folder);
        viewer.hear(ToViewer::Control(Control::Yours));
        viewer.hear(ToViewer::Form(Some(Menu::Server {
            formname: "sign".into(),
            formspec: SIGN.into(),
        })));
        let mut harness = window(viewer);
        wait_until(&mut harness, |viewer| {
            viewer.popup.is_some() && viewer.popup_area.is_some()
        });
        // the form is where it will stay once the window has its size
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(10));
            harness.step();
        }
        asked(&mut harness);

        let at = part_at(&harness, "word");
        click_at(&mut harness, at);
        harness
            .input_mut()
            .events
            .push(egui::Event::Text("hi".into()));
        harness.step();
        assert_eq!(asked(&mut harness), []);
        // an I in a field is a letter, not the way to the inventory
        press(&mut harness, egui::Key::I);
        assert_ne!(harness.state().tab, Tab::Options);

        let at = part_at(&harness, "sure");
        click_at(&mut harness, at);
        let ticked = answered(&mut harness);
        assert!(
            ticked.contains(&("sure".into(), "true".into())),
            "{ticked:?}"
        );
        assert!(ticked.contains(&("word".into(), "hi".into())), "{ticked:?}");

        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        let at = part_at(&harness, "bar");
        click_at(&mut harness, at);
        let moved = answered(&mut harness);
        assert!(
            moved.contains(&("bar".into(), "CHG:500".into())),
            "{moved:?}"
        );

        wait_until(&mut harness, |viewer| viewer.popup.is_some());
        let at = part_at(&harness, "ok");
        click_at(&mut harness, at);
        let pressed = answered(&mut harness);
        assert!(pressed.contains(&("ok".into(), "OK".into())), "{pressed:?}");
        // the rest of the form goes with it, as it was left
        assert!(
            pressed.contains(&("word".into(), "hi".into())),
            "{pressed:?}"
        );
        // a button of this kind leaves the form open
        assert!(harness.state().popup.is_some());

        press(&mut harness, egui::Key::Escape);
        let closed = answered(&mut harness);
        assert!(
            closed.contains(&("quit".into(), "true".into())),
            "{closed:?}"
        );
        assert!(harness.state().popup.is_none());

        // a dropdown opens its items, and Esc then puts away only those
        viewer_form_again(&mut harness);
        let at = part_at(&harness, "kind");
        click_at(&mut harness, at);
        press(&mut harness, egui::Key::Escape);
        assert_eq!(asked(&mut harness), []);
        assert!(harness.state().popup.is_some());
        click_at(&mut harness, at);
        click(&mut harness, "b");
        let chosen = answered(&mut harness);
        assert!(chosen.contains(&("kind".into(), "b".into())), "{chosen:?}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_key_is_changed_in_the_options_and_then_does_what_the_old_one_did() {
        let folder = folder("keys");
        let file = folder.join("options");
        let mut viewer = Viewer::default();
        viewer.keep_options_in(file.clone());
        viewer.hear(ToViewer::Control(Control::Yours));
        let mut harness = window(viewer);
        click(&mut harness, "Options");
        click(&mut harness, "Keys");
        click(&mut harness, "Forward: W");
        assert!(shows(&harness, "Forward: press a key"));
        press(&mut harness, egui::Key::C);
        // the key chosen does nothing else this time: C switches the view
        assert_eq!(harness.state().view, View::FirstPerson);
        assert!(harness.query_by_label("Forward: C").is_some());
        // and what had it has the old one
        assert!(harness.query_by_label("Switch the view: W").is_some());

        harness.state_mut().pilot.look = Some((0.0, 0.0));
        harness.state_mut().asked.clear();
        harness.key_down(egui::Key::C);
        harness.step();
        harness.step();
        assert_eq!(asked(&mut harness), [ToBot::Move(walking_forward())]);

        let mut again = Viewer::default();
        again.keep_options_in(file);
        assert_eq!(again.keys.of(Action::Forward), egui::Key::C);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_void_chest_has_the_ender_tab() {
        let mut viewer = Viewer::default();
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        viewer.hear(holds(list("void_chest:void_chest", &[""])));
        assert_eq!(viewer.tabs(), [Tab::Inventory, Tab::Ender, Tab::Options]);
    }

    /// A viewer of the bot of [`cube_ahead`], with all it needs to draw.
    fn placed(folder: &std::path::Path) -> Viewer {
        let mut viewer = Viewer {
            view_size: [200, 120],
            ..Viewer::default()
        };
        viewer.hear(ToViewer::Welcome {
            player_name: "ada".into(),
            protocol: 51,
            server: None,
        });
        for message in cube_ahead() {
            viewer.hear(ToViewer::Message(message.encode().unwrap()));
        }
        viewer.take_pictures(Some(Pictures::new(
            DirMediaCache::new(folder).unwrap(),
            Vec::new(),
        )));
        viewer
    }

    #[track_caller]
    /// A bot at the origin facing +z, with a red cube at its eyes' height two
    /// nodes ahead, and nothing else.
    fn cube_ahead() -> Vec<ToClient> {
        let at = V3f {
            x: 0.0,
            y: 16.0,
            z: 20.0,
        };
        let init = ObjectInit {
            name: "cube".into(),
            is_player: false,
            id: 2,
            position: at,
            rotation: V3f::default(),
            hp: 1,
            messages: Vec::new(),
        };
        let properties = ObjectProperties {
            visual: "cube".into(),
            textures: vec!["red.png".into(); 6],
            ..ObjectProperties::default()
        };
        vec![
            ToClient::ItemDef {
                data: vec![0, 0, 0, 0, 0],
            },
            ToClient::NodeDef {
                data: vec![1, 0, 0, 0, 0, 0, 0],
            },
            ToClient::ActiveObjectRemoveAdd {
                removed: Vec::new(),
                added: vec![AddedObject {
                    id: 2,
                    kind: ACTIVEOBJECT_TYPE_GENERIC,
                    init: init.encode().unwrap(),
                }],
            },
            ToClient::ActiveObjectMessages(vec![ObjectMessage {
                id: 2,
                data: ObjectCommand::SetProperties(Box::new(properties)).encode(),
            }]),
            ToClient::MovePlayer {
                position: V3f::default(),
                pitch: 0.0,
                yaw: 0.0,
            },
        ]
    }

    #[test]
    fn what_is_watched_is_shown() {
        let watched = Watched {
            connection: Connection::Kicked("flying".into()),
            position: Some([1.0, -2.25, 30.5]),
            chat: vec!["<ada> hi".into()],
            activity: vec!["Looking for iron".into()],
            control: Control::Yours,
            ..Watched::default()
        };
        let viewer = Viewer {
            watched,
            ..Viewer::default()
        };
        let harness = window(viewer);
        for text in [
            "Kicked: flying",
            "x 1.0",
            "y -2.2",
            "z 30.5",
            "<ada> hi",
            "Looking for iron",
            "🎮 You have control",
        ] {
            assert!(harness.query_by_label(text).is_some(), "{text}");
        }
    }

    /// A window of a viewer that has control and a view to click.
    fn steering() -> Harness<'static, Viewer> {
        let mut viewer = Viewer::default();
        viewer.hear(ToViewer::Control(Control::Yours));
        let mut harness = window(viewer);
        harness.hover_at(egui::pos2(300.0, 300.0));
        harness.step();
        harness.drag_at(egui::pos2(300.0, 300.0));
        harness.step();
        harness.drop_at(egui::pos2(300.0, 300.0));
        harness.step();
        assert!(harness.state().pilot.look.is_some());
        harness.state_mut().asked.clear();
        harness
    }

    fn asked(harness: &mut Harness<'_, Viewer>) -> Vec<ToBot> {
        std::mem::take(&mut harness.state_mut().asked)
    }

    fn walking_forward() -> Moves {
        Moves {
            forward: true,
            ..Moves::default()
        }
    }

    #[test]
    fn control_is_taken_and_given_up_with_a_button() {
        let mut viewer = Viewer::default();
        viewer.hear(ToViewer::Control(Control::Free));
        let mut harness = window(viewer);
        click(&mut harness, "Take control");
        assert_eq!(asked(&mut harness), [ToBot::Control(true)]);
        harness.state_mut().hear(ToViewer::Control(Control::Yours));
        harness.run();
        assert!(shows(&harness, "Click the view to steer"));
        click(&mut harness, "Release control");
        assert_eq!(asked(&mut harness), [ToBot::Control(false)]);
    }

    #[test]
    fn the_keys_walk_and_the_mouse_looks_until_escape() {
        let mut harness = steering();
        harness.key_down(egui::Key::W);
        harness.step();
        harness.step();
        assert_eq!(asked(&mut harness), [ToBot::Move(walking_forward())]);
        // right and down
        harness.event(egui::Event::MouseMoved(egui::vec2(50.0, 25.0)));
        harness.step();
        assert_eq!(
            asked(&mut harness),
            [ToBot::Look {
                pitch: 5.0,
                yaw: 350.0,
            }]
        );
        harness.key_press(egui::Key::Escape);
        harness.step();
        assert_eq!(harness.state().pilot.look, None);
        assert_eq!(asked(&mut harness), [ToBot::Move(Moves::default())]);
        // the mouse and keys are the window's again
        harness.event(egui::Event::MouseMoved(egui::vec2(50.0, 0.0)));
        harness.step();
        assert_eq!(asked(&mut harness), []);
    }

    #[test]
    fn flying_is_switched_and_stays_so() {
        let mut harness = steering();
        harness.key_press(egui::Key::K);
        harness.step();
        harness.step();
        let flying = Moves {
            fly: true,
            ..Moves::default()
        };
        assert_eq!(asked(&mut harness), [ToBot::Move(flying)]);
        harness.key_press(egui::Key::Escape);
        harness.step();
        assert_eq!(asked(&mut harness), []);
    }

    fn press(harness: &mut Harness<'_, Viewer>, key: egui::Key) {
        harness.key_press(key);
        harness.step();
        harness.step();
    }

    #[test]
    fn what_is_switched_on_is_shown_to_the_one_in_control() {
        let mut harness = steering();
        for text in ["Flying (K): off", "Fast (J): off", "Noclip (H): off"] {
            assert!(harness.query_by_label(text).is_some(), "{text}");
        }
        press(&mut harness, egui::Key::H);
        assert!(shows(&harness, "Noclip (H): on, but only while flying"));
        press(&mut harness, egui::Key::K);
        press(&mut harness, egui::Key::J);
        for text in ["Flying (K): on", "Fast (J): on", "Noclip (H): on"] {
            assert!(harness.query_by_label(text).is_some(), "{text}");
        }
        harness.state_mut().hear(ToViewer::Control(Control::Free));
        harness.step();
        harness.step();
        assert!(!shows(&harness, "Flying"));
    }

    fn mouse(button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(300.0, 300.0),
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_mouse_buttons_are_told_even_for_a_click_within_a_frame() {
        let mut harness = steering();
        let left = egui::PointerButton::Primary;
        harness
            .input_mut()
            .events
            .extend([mouse(left, true), mouse(left, false)]);
        harness.step();
        let buttons = |dig, place| ToBot::Buttons { dig, place };
        assert_eq!(
            asked(&mut harness),
            [buttons(true, false), buttons(false, false)]
        );
        // one still held is let go with the mouse
        harness.event(mouse(egui::PointerButton::Secondary, true));
        harness.step();
        harness.key_press(egui::Key::Escape);
        harness.step();
        assert_eq!(
            asked(&mut harness),
            [buttons(false, true), buttons(false, false)]
        );
    }

    #[test]
    fn a_number_key_chooses_a_hotbar_slot() {
        let mut harness = steering();
        press(&mut harness, egui::Key::Num3);
        assert_eq!(asked(&mut harness), [ToBot::Wield(2)]);
        press(&mut harness, egui::Key::Num0);
        assert_eq!(asked(&mut harness), [ToBot::Wield(9)]);
    }

    #[test]
    fn losing_control_lets_go_of_the_mouse() {
        let mut harness = steering();
        harness.state_mut().hear(ToViewer::Control(Control::Off));
        harness.step();
        assert_eq!(harness.state().pilot.look, None);
        assert!(!shows(&harness, "Say"));
    }

    #[test]
    fn t_opens_the_chat_and_enter_says_the_line() {
        let mut harness = steering();
        // a press and what it types come in one frame, as from a keyboard
        harness.input_mut().events.extend([
            egui::Event::Key {
                key: egui::Key::T,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("t".into()),
        ]);
        harness.step();
        harness.step();
        assert_eq!(harness.state().pilot.look, None);
        harness.event(egui::Event::Text("hello".into()));
        harness.step();
        harness.key_press(egui::Key::Enter);
        harness.step();
        harness.step();
        assert_eq!(asked(&mut harness), [ToBot::Chat("hello".into())]);
        // and back to steering
        assert!(harness.state().pilot.look.is_some());
    }

    #[test]
    fn ones_own_look_shows_at_once() {
        let Some((device, queue)) = card() else {
            eprintln!("no graphics card to test with: skipped");
            return;
        };
        let folder = folder("look");
        let mut viewer = placed(&folder);
        let mut painter = Painter::new(&device, &queue);
        for _ in 0..500 {
            if viewer.draw_world(&mut painter).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let outlined = |viewer: &Viewer| {
            let (_, mesh) = viewer.moving.as_ref().unwrap();
            mesh.textures.iter().any(|t| t.name.starts_with("[fill"))
        };
        // at the cube ahead
        assert!(outlined(&viewer));
        viewer.pilot.look = Some((10.0, 45.0));
        viewer.draw_world(&mut painter).unwrap();
        assert!(!outlined(&viewer));
        // a dig cracks the node, further along as time goes by
        let dig = Dig {
            position: [5, 5, 5],
            so_far: 0.0,
            takes: 0.05,
        };
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        block.set_node(V3s16 { x: 5, y: 5, z: 5 }, Node::new(CONTENT_UNKNOWN));
        let block = ToClient::BlockData {
            pos: V3s16 { x: 0, y: 0, z: 0 },
            data: block.encode_network(),
        };
        viewer.hear(ToViewer::Message(block.encode().unwrap()));
        let cracks = |viewer: &mut Viewer, painter: &mut Painter| {
            viewer.draw_world(painter);
            let (_, mesh) = viewer.moving.as_ref().unwrap();
            let cracked = mesh
                .textures
                .iter()
                .find(|t| t.name.starts_with("[fill:16x16"));
            cracked.map(|t| t.name.len())
        };
        viewer.hear(ToViewer::Digging(Some(dig)));
        let early = cracks(&mut viewer, &mut painter).expect("cracks");
        std::thread::sleep(Duration::from_millis(60));
        assert!(cracks(&mut viewer, &mut painter).unwrap() > early);
        viewer.hear(ToViewer::Digging(None));
        assert_eq!(cracks(&mut viewer, &mut painter), None);
        let (camera, _) = viewer.moving.as_ref().unwrap();
        assert_eq!((camera.pitch, camera.yaw), (10.0, 45.0));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn control_is_taken_over_a_link() {
        let viewers = Viewers::listen(Options::default()).unwrap();
        viewers.allow_control(true);
        let viewer = Viewer {
            address: viewers.address().to_string(),
            token: viewers.token().into(),
            ..Viewer::default()
        };
        let mut harness = window(viewer);
        click(&mut harness, "Connect");
        wait_for(&mut harness, "Control is free");
        click(&mut harness, "Take control");
        wait_for(&mut harness, "You have control");
        click(&mut harness, "Release control");
        wait_for(&mut harness, "Control is free");
    }

    #[test]
    fn a_tab_is_chosen_by_clicking_it() {
        let mut viewer = Viewer::default();
        viewer.watched.has_armor = true;
        viewer.watched.has_ender_chest = true;
        let mut harness = window(viewer);
        click(&mut harness, "Armor");
        assert!(harness.query_by_label("No armor yet").is_some());
        click(&mut harness, "Options");
        assert!(harness.query_by_label("First person").is_some());
        click(&mut harness, "Ender");
        // the chest goes, and its tab with it
        harness.state_mut().watched.has_ender_chest = false;
        harness.run();
        assert!(harness.query_by_label("Ender").is_none());
        assert!(harness.query_by_label("No inventory yet").is_some());
    }

    #[test]
    fn the_side_column_can_be_hidden() {
        let mut harness = window(Viewer::default());
        click(&mut harness, "Hide panel");
        assert!(harness.query_by_label("Options").is_none());
        assert!(harness.query_by_label("What the bot is doing").is_none());
        assert!(harness.query_by_label("Chat").is_some());
        click(&mut harness, "Show panel");
        assert!(harness.query_by_label("Options").is_some());
    }
}
