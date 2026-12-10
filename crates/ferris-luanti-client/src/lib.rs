//! A viewer showing what a ferris-luanti bot sees.
//!
//! The window has the view of the world with the player's position and the chat
//! under it, and a column that can be hidden: tabs over what the bot program
//! says it is doing. It connects to a bot that accepts viewers
//! (`ferris_luanti::viewer`) from a form, or from the command line.

pub mod gpu;
mod link;
mod media;

use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use eframe::egui;
use egui::{CentralPanel, Panel, ScrollArea, TextEdit, Ui};
use ferris_luanti::media_cache::MediaCache;
use ferris_luanti::proto::message::{ChatKind, ToClient};
use ferris_luanti::proto::text::unescape_enriched;
use ferris_luanti::proto::wire::V3f;
use ferris_luanti::session::{Event, Mirror};
use ferris_luanti::viewer::link::{Status, ToViewer};

use link::{Heard, Link};
use media::Pictures;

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

/// Whether this viewer can control the bot at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Control {
    /// The bot program never allows it.
    #[default]
    WatchOnly,
    /// The bot program has turned it off for now.
    Off,
    /// Nobody has it.
    Free,
    /// This viewer has it.
    Yours,
    /// This viewer has it, but the bot program is acting, which comes first.
    BotActing,
}

impl Control {
    fn text(self) -> &'static str {
        match self {
            Self::WatchOnly => "👁 Watch only",
            Self::Off => "🔒 Control is off",
            Self::Free => "🔓 Control is free",
            Self::Yours => "🎮 You have control",
            Self::BotActing => "⏸ The bot is acting: your input is ignored",
        }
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
            Self::Options => "No options yet",
        }
    }
}

/// The viewer's window.
pub struct Viewer {
    /// What is shown.
    pub watched: Watched,
    /// The bot's address, as in the form.
    address: String,
    /// Its token, as in the form.
    token: String,
    /// Why there is no link, if something went wrong.
    problem: Option<String>,
    link: Option<Link>,
    /// The folder media files are kept in.
    media_folder: PathBuf,
    /// The textures and models, as far as they have been fetched; `Some(None)`
    /// if the bot has none to give.
    pictures: Option<Option<Pictures>>,
    /// The bot's state, rebuilt from what it sends.
    copy: Option<Mirror>,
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
            media_folder: media::usual_folder(),
            pictures: None,
            copy: None,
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
        self.watched = Watched {
            connection: Connection::Connecting,
            ..Watched::default()
        };
        self.problem = None;
        let address = self.address.trim().to_string();
        let token = self.token.trim().to_string();
        let folder = self.media_folder.clone();
        self.link = Some(Link::new(address, token, folder, ctx.clone()));
    }

    fn disconnect(&mut self) {
        self.link = None;
        self.copy = None;
        self.pictures = None;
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
                Ok(Heard::Frame(frame)) => self.hear(frame),
                Ok(Heard::Media(pictures)) => self.pictures = Some(pictures),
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
            } => {
                self.watched.position = None;
                self.watched.chat.clear();
                self.copy = None;
                self.pictures = None;
                Mirror::new(&player_name, protocol, now).map(|copy| {
                    self.copy = Some(copy);
                    Vec::new()
                })
            }
            ToViewer::Message(bytes) => match (&mut self.copy, ToClient::decode(&bytes)) {
                (Some(copy), Ok(message)) => copy.apply(message, now),
                (_, Err(error)) => Err(error.into()),
                (None, _) => return,
            },
            ToViewer::Payload(bytes) => match &mut self.copy {
                Some(copy) => copy.apply_payload(&bytes, now),
                None => return,
            },
            ToViewer::Player {
                position: [x, y, z],
                pitch,
                yaw,
                wield_index,
            } => match &mut self.copy {
                Some(copy) => {
                    copy.place(V3f { x, y, z }, pitch, yaw, wield_index);
                    Ok(Vec::new())
                }
                None => return,
            },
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
            // the link's thread sees to these
            ToViewer::Media(_) | ToViewer::File { .. } => return,
            ToViewer::Activity(text) => {
                keep(&mut self.watched.activity, &text);
                return;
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
            self.watched.position = copy
                .session()
                .player()
                .position()
                .map(|at| [at.x, at.y, at.z].map(f64::from));
        }
    }

    /// The media file of this name, once it has been fetched.
    pub fn media(&self, name: &str) -> Option<Vec<u8>> {
        let pictures = self.pictures.as_ref()?.as_ref()?;
        pictures.cache.get(pictures.files.get(name)?)
    }

    /// Draws the whole window.
    pub fn show(&mut self, ui: &mut Ui) {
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
                ui.strong("Chat");
                lines(ui, "chat lines", &self.watched.chat);
            });
        Panel::bottom("position").show(ui, |ui| self.position_bar(ui));
        CentralPanel::default().show(ui, |ui| {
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
            if self.link.is_none() {
                self.form(ui);
            }
            ui.allocate_space(ui.available_size());
        });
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
                ui.label(self.watched.control.text());
            });
        });
    }

    fn side(&mut self, ui: &mut Ui) {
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
            ui.label(self.tab.empty());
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

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use ferris_luanti::media_cache::sha1_of;
    use ferris_luanti::viewer::link::{Hello, ToBot};
    use ferris_luanti::viewer::{Options, Viewers};
    use std::net::TcpListener;
    use std::path::Path;

    use super::*;

    fn window(viewer: Viewer) -> Harness<'static, Viewer> {
        let mut harness = Harness::new_ui_state(|ui, viewer: &mut Viewer| viewer.show(ui), viewer);
        harness.set_size(egui::vec2(1280.0, 800.0));
        harness.run();
        harness
    }

    fn click(harness: &mut Harness<'_, Viewer>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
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
        });
        viewer.hear(ToViewer::Message(message(said("bob", "before"))));
        viewer.hear(ToViewer::Payload(message(said("bob", "\x1b(c@red)after"))));
        viewer.hear(ToViewer::Player {
            position: [1.0, 2.0, 3.0],
            pitch: 0.0,
            yaw: 0.0,
            wield_index: 0,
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
            let (mut stream, _) = listener.accept().unwrap();
            Hello::read(&mut stream).unwrap();
            let welcome = ToViewer::Welcome {
                player_name: "ada".into(),
                protocol: 51,
            };
            welcome.write(&mut stream).unwrap();
            ToViewer::Media(files).write(&mut stream).unwrap();
            let mut asked = Vec::new();
            while let Ok(ToBot::Want(wanted)) = ToBot::read(&mut stream) {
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
    fn what_is_watched_is_shown() {
        let watched = Watched {
            connection: Connection::Kicked("flying".into()),
            position: Some([1.0, -2.25, 30.5]),
            chat: vec!["<ada> hi".into()],
            activity: vec!["Looking for iron".into()],
            control: Control::BotActing,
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
            "⏸ The bot is acting: your input is ignored",
        ] {
            assert!(harness.query_by_label(text).is_some(), "{text}");
        }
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
        assert!(harness.query_by_label("No options yet").is_some());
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
