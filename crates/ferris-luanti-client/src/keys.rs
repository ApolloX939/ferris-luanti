//! Which key does what in the window: Luanti's keys unless changed.

use std::collections::BTreeMap;

use eframe::egui::Key;

/// Something a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Action {
    Forward,
    Back,
    Left,
    Right,
    Jump,
    Sneak,
    Aux1,
    Fly,
    Fast,
    Noclip,
    Chat,
    Command,
    Inventory,
    View,
    /// A slot of the hotbar, counting from 0.
    Slot(u8),
}

/// Every action, what it is called, its name in the options file and Luanti's
/// key for it.
pub(crate) const ACTIONS: [(Action, &str, &str, Key); 24] = [
    (Action::Forward, "Forward", "forward", Key::W),
    (Action::Back, "Back", "back", Key::S),
    (Action::Left, "Left", "left", Key::A),
    (Action::Right, "Right", "right", Key::D),
    (Action::Jump, "Jump or climb", "jump", Key::Space),
    (Action::Sneak, "Sneak or descend", "sneak", Key::ShiftLeft),
    (Action::Aux1, "Aux1 (run while fast is on)", "aux1", Key::E),
    (Action::Fly, "Flying on or off", "fly", Key::K),
    (Action::Fast, "Fast on or off", "fast", Key::J),
    (Action::Noclip, "Noclip on or off", "noclip", Key::H),
    (Action::Chat, "Chat", "chat", Key::T),
    (Action::Command, "Command", "command", Key::Slash),
    (Action::Inventory, "Inventory", "inventory", Key::I),
    (Action::View, "Switch the view", "view", Key::C),
    (Action::Slot(0), "Hotbar slot 1", "slot1", Key::Num1),
    (Action::Slot(1), "Hotbar slot 2", "slot2", Key::Num2),
    (Action::Slot(2), "Hotbar slot 3", "slot3", Key::Num3),
    (Action::Slot(3), "Hotbar slot 4", "slot4", Key::Num4),
    (Action::Slot(4), "Hotbar slot 5", "slot5", Key::Num5),
    (Action::Slot(5), "Hotbar slot 6", "slot6", Key::Num6),
    (Action::Slot(6), "Hotbar slot 7", "slot7", Key::Num7),
    (Action::Slot(7), "Hotbar slot 8", "slot8", Key::Num8),
    (Action::Slot(8), "Hotbar slot 9", "slot9", Key::Num9),
    (Action::Slot(9), "Hotbar slot 10", "slot10", Key::Num0),
];

/// The key for each action.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    /// Only what is not Luanti's.
    changed: BTreeMap<Action, Key>,
}

fn usual(action: Action) -> Key {
    ACTIONS
        .iter()
        .find(|(of, ..)| *of == action)
        // there is no action but those listed
        .map_or(Key::F35, |&(.., key)| key)
}

impl Keys {
    /// The key that does `action`.
    pub(crate) fn of(&self, action: Action) -> Key {
        let changed = self.changed.get(&action);
        changed.copied().unwrap_or_else(|| usual(action))
    }

    /// Gives `action` this key. What had it takes the one `action` had, so
    /// that no key does two things. Esc stays what lets go.
    pub(crate) fn bind(&mut self, action: Action, key: Key) {
        if key == Key::Escape {
            return;
        }
        let old = self.of(action);
        let other = ACTIONS
            .iter()
            .map(|&(other, ..)| other)
            .find(|&other| other != action && self.of(other) == key);
        if let Some(other) = other {
            self.put(other, old);
        }
        self.put(action, key);
    }

    fn put(&mut self, action: Action, key: Key) {
        if key == usual(action) {
            self.changed.remove(&action);
        } else {
            self.changed.insert(action, key);
        }
    }

    /// Whether any is not Luanti's.
    pub(crate) fn is_changed(&self) -> bool {
        !self.changed.is_empty()
    }

    /// The changed ones, as the options file holds them.
    pub(crate) fn lines(&self) -> String {
        let changed = ACTIONS.iter().filter_map(|(action, _, word, _)| {
            let key = self.changed.get(action)?;
            Some(format!("key.{word}={}\n", key.name()))
        });
        changed.collect()
    }

    /// Takes up a line of the options file: what follows `key.`, and the
    /// key's name. One that says nothing known is passed over.
    pub(crate) fn read(&mut self, word: &str, name: &str) {
        let action = ACTIONS.iter().find(|(_, _, of, _)| *of == word);
        if let (Some(&(action, ..)), Some(key)) = (action, Key::from_name(name)) {
            self.bind(action, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_given_to_another_action_changes_places() {
        let mut keys = Keys::default();
        keys.bind(Action::Forward, Key::S);
        assert_eq!(
            (keys.of(Action::Forward), keys.of(Action::Back)),
            (Key::S, Key::W)
        );
        keys.bind(Action::Chat, Key::Escape);
        assert_eq!(keys.of(Action::Chat), Key::T);
        keys.bind(Action::Forward, Key::W);
        assert_eq!(keys, Keys::default());
    }

    #[test]
    fn what_was_changed_can_be_read_back() {
        let mut keys = Keys::default();
        keys.bind(Action::Aux1, Key::ControlLeft);
        keys.bind(Action::Slot(0), Key::F1);
        let mut read = Keys::default();
        for line in keys.lines().lines() {
            let (word, name) = line.strip_prefix("key.").unwrap().split_once('=').unwrap();
            read.read(word, name);
        }
        assert_eq!(read, keys);
    }
}
