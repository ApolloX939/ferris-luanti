//! A viewer showing what a ferris-luanti bot sees.
//!
//! The window has the view of the world with the player's position and the chat
//! under it, and a column that can be hidden: tabs over what the bot program
//! says it is doing. It does not connect to a bot yet.

use eframe::egui;
use egui::{CentralPanel, Panel, ScrollArea, Ui};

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
#[derive(Debug)]
pub struct Viewer {
    /// What is shown.
    pub watched: Watched,
    tab: Tab,
    side_open: bool,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            watched: Watched::default(),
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
            ui.allocate_space(ui.available_size());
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
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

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
