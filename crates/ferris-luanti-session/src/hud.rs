//! What the server has put on the player's screen.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use ferris_luanti_proto::hud::{
    HUD_FLAGS_DEFAULT, HUD_PARAM_HOTBAR_IMAGE, HUD_PARAM_HOTBAR_SELECTED_IMAGE, HudElement,
};
use ferris_luanti_proto::message::{ChatKind, ToClient};

/// How many lines of chat are on the screen at most, and for how long
/// (Luanti's `recent_chat_messages` default and `ChatBackend::step`).
const CHAT_LINES: usize = 6;
const CHAT_STAYS: Duration = Duration::from_secs(60);

/// The elements the server has added, which parts of Luanti's own screen it
/// shows, and the hotbar's look.
#[derive(Debug, Clone, PartialEq)]
pub struct Hud {
    elements: BTreeMap<u32, HudElement>,
    flags: u32,
    hotbar_image: String,
    hotbar_selected_image: String,
    /// The latest lines of chat, oldest first, with when each came.
    chat: VecDeque<(Duration, String)>,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            elements: BTreeMap::new(),
            flags: HUD_FLAGS_DEFAULT,
            hotbar_image: String::new(),
            hotbar_selected_image: String::new(),
            chat: VecDeque::new(),
        }
    }
}

impl Hud {
    /// The elements, by the id the server gave each, in the order they were
    /// added.
    pub fn elements(&self) -> &BTreeMap<u32, HudElement> {
        &self.elements
    }

    /// Which parts of the screen show: bits of `HUD_FLAG_*`, all of them
    /// until the server says otherwise.
    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// Whether every one of these `HUD_FLAG_*` bits is on.
    pub fn shows(&self, flag: u32) -> bool {
        self.flags & flag == flag
    }

    /// The texture behind the hotbar's slots, empty for none.
    pub fn hotbar_image(&self) -> &str {
        &self.hotbar_image
    }

    /// The texture around the chosen slot, empty for none.
    pub fn hotbar_selected_image(&self) -> &str {
        &self.hotbar_selected_image
    }

    /// The lines of chat still on the screen at `now`, oldest first: the
    /// last six, each for a minute. They are as Luanti puts them together,
    /// escape sequences and all.
    pub fn chat(&self, now: Duration) -> impl Iterator<Item = &str> {
        self.chat
            .iter()
            .filter(move |(came, _)| now.saturating_sub(*came) <= CHAT_STAYS)
            .map(|(_, line)| line.as_str())
    }

    /// Takes in a line of chat (`Client::getChatMessage` and
    /// `ChatBackend::addMessage`).
    pub(crate) fn hear(&mut self, kind: ChatKind, sender: &str, message: &str, now: Duration) {
        let whole = match kind {
            ChatKind::Normal if !sender.is_empty() => format!("<{sender}> {message}"),
            _ => message.to_string(),
        };
        for line in whole.lines() {
            self.chat.push_back((now, line.to_string()));
        }
        while self.chat.len() > CHAT_LINES {
            self.chat.pop_front();
        }
    }

    /// Takes a message in, if it is one of the screen's. Mirrors
    /// `Game::handleClientEvent_Hud*` and `Client::handleCommand_Hud*`.
    pub(crate) fn handle(&mut self, message: &ToClient) {
        match message {
            ToClient::HudAdd { id, element } => {
                // one with that id is already there: the new one is dropped
                self.elements.entry(*id).or_insert_with(|| element.clone());
            }
            ToClient::HudRemove { id } => {
                self.elements.remove(id);
            }
            ToClient::HudChange { id, change } => {
                if let Some(element) = self.elements.get_mut(id) {
                    change.apply(element);
                }
            }
            ToClient::HudSetFlags { flags, mask } => {
                self.flags = self.flags & !mask | flags;
            }
            ToClient::HudSetParam { param, value } => {
                let text = || String::from_utf8_lossy(value).into_owned();
                match *param {
                    HUD_PARAM_HOTBAR_IMAGE => self.hotbar_image = text(),
                    HUD_PARAM_HOTBAR_SELECTED_IMAGE => self.hotbar_selected_image = text(),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::hud::{HUD_FLAG_CROSSHAIR, HUD_FLAG_HOTBAR, HudChange, HudKind};

    use super::*;

    fn add(id: u32, text: &str) -> ToClient {
        ToClient::HudAdd {
            id,
            element: HudElement {
                kind: HudKind::Text,
                text: text.into(),
                ..HudElement::default()
            },
        }
    }

    #[test]
    fn the_last_six_lines_of_chat_stay_a_minute() {
        let mut hud = Hud::default();
        let at = Duration::from_secs;
        hud.hear(ChatKind::Raw, "", "one\ntwo", at(0));
        hud.hear(ChatKind::Normal, "ada", "three", at(30));
        let shown = |hud: &Hud, now| hud.chat(now).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(shown(&hud, at(60)), ["one", "two", "<ada> three"]);
        assert_eq!(shown(&hud, at(61)), ["<ada> three"]);
        assert!(shown(&hud, at(91)).is_empty());
        for n in 4..9 {
            hud.hear(ChatKind::System, "", &n.to_string(), at(40));
        }
        assert_eq!(
            shown(&hud, at(40)),
            ["<ada> three", "4", "5", "6", "7", "8"]
        );
    }

    #[test]
    fn elements_come_and_go_by_the_servers_ids() {
        let mut hud = Hud::default();
        hud.handle(&add(2, "two"));
        hud.handle(&add(0, "zero"));
        // one with the same id is not added over
        hud.handle(&add(2, "again"));
        let texts: Vec<_> = hud.elements().values().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["zero", "two"]);
        hud.handle(&ToClient::HudChange {
            id: 2,
            change: HudChange::Text("changed".into()),
        });
        // a change to what is not there does nothing
        hud.handle(&ToClient::HudChange {
            id: 9,
            change: HudChange::Number(1),
        });
        assert_eq!(hud.elements()[&2].text, "changed");
        hud.handle(&ToClient::HudRemove { id: 0 });
        hud.handle(&ToClient::HudRemove { id: 0 });
        assert_eq!(hud.elements().len(), 1);
    }

    #[test]
    fn the_flags_start_all_on_and_the_mask_says_which_change() {
        let mut hud = Hud::default();
        assert!(hud.shows(HUD_FLAG_HOTBAR | HUD_FLAG_CROSSHAIR));
        hud.handle(&ToClient::HudSetFlags {
            flags: 0,
            mask: HUD_FLAG_CROSSHAIR,
        });
        assert!(hud.shows(HUD_FLAG_HOTBAR) && !hud.shows(HUD_FLAG_CROSSHAIR));
        // the mask's bits take the flags' values
        hud.handle(&ToClient::HudSetFlags {
            flags: HUD_FLAG_CROSSHAIR,
            mask: HUD_FLAG_HOTBAR | HUD_FLAG_CROSSHAIR,
        });
        assert!(!hud.shows(HUD_FLAG_HOTBAR) && hud.shows(HUD_FLAG_CROSSHAIR));
    }

    #[test]
    fn the_hotbar_images_are_kept() {
        let mut hud = Hud::default();
        for (param, name) in [(2, "slots.png"), (3, "chosen.png"), (7, "other.png")] {
            hud.handle(&ToClient::HudSetParam {
                param,
                value: name.into(),
            });
        }
        assert_eq!(hud.hotbar_image(), "slots.png");
        assert_eq!(hud.hotbar_selected_image(), "chosen.png");
    }
}
