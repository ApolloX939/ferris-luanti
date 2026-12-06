//! Technic's chests: iron, copper, silver, gold and mithril, each bigger
//! than the last and with more to it. Each is open, locked (only its owner
//! uses it) or protected (only who may build there does).
//!
//! Every chest sorts what it holds, by one of five orders, and has a label,
//! its infotext. From copper up a chest can sort itself each time it is
//! closed; from silver up it moves items to and from the player at a press
//! ([`QuickMove`]); a gold chest takes a color, which is in its node name.
//! Its form is in its node metadata, which the server sends every client,
//! so these read it from the map and answer it as a player does; the chest
//! must be in reach.

use ferris_luanti_proto::formspec::Form;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::{Technic, field, number, stacks};
use crate::client::ClientError;
use crate::command::ReplyTiming;
use crate::mods::{ModError, plain};
use crate::session::{AuthProvider, Event, Session};

/// A chest's list of what it holds.
const MAIN_LIST: &str = "main";

/// The name a node's own form is answered with.
const NODE_FORM: &str = "";

/// The colors a gold chest can be, as its node names end.
const COLORS: [&str; 15] = [
    "black",
    "blue",
    "brown",
    "cyan",
    "dark_green",
    "dark_grey",
    "green",
    "grey",
    "magenta",
    "orange",
    "pink",
    "red",
    "violet",
    "white",
    "yellow",
];

/// What a chest is made of, which sets its size and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChestMaterial {
    /// 9 × 5: sorts, has a label.
    Iron,
    /// 12 × 5: sorts itself too.
    Copper,
    /// 12 × 6: moves items to and from the player at a press too.
    Silver,
    /// 15 × 6: can be colored too.
    Gold,
    /// 15 × 6: talks over digilines too, where that mod is.
    Mithril,
}

impl ChestMaterial {
    /// Each material, by how its chests' node names start after `technic:`.
    const ALL: [(&str, Self); 5] = [
        ("iron_", Self::Iron),
        ("copper_", Self::Copper),
        ("silver_", Self::Silver),
        ("gold_", Self::Gold),
        ("mithril_", Self::Mithril),
    ];
}

/// Who may use a chest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChestLock {
    /// Anyone.
    Open,
    /// Only its owner.
    Locked,
    /// Only who may build where it is.
    Protected,
}

/// The order a chest sorts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    /// By item name.
    Item,
    /// Most first.
    Quantity,
    /// Nodes, then tools, then craft items.
    Type,
    /// Tools first, least worn first.
    Wear,
    /// By description, numbers in it by value.
    Natural,
}

impl SortMode {
    /// Each order, by the number technic gives it, from 0: the order its
    /// button moves through them.
    const ALL: [Self; 5] = [
        Self::Item,
        Self::Quantity,
        Self::Type,
        Self::Wear,
        Self::Natural,
    ];
}

/// What a silver, gold or mithril chest's quick move buttons move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickMove {
    /// All the player's main list into the chest.
    AllToChest,
    /// What of the player's main list the chest holds some of already.
    MatchingToChest,
    /// All the chest holds into the player's main list.
    AllToPlayer,
}

/// A technic chest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chest {
    /// Where it is.
    pub pos: V3s16,
    /// What it is made of.
    pub material: ChestMaterial,
    /// Who may use it.
    pub lock: ChestLock,
    /// Its color, such as `red`, for a gold chest given one.
    pub color: Option<String>,
    /// Who owns it, for a locked chest.
    pub owner: Option<String>,
    /// Its label: the text its infotext shows.
    pub label: String,
    /// The order it sorts in.
    pub sort_mode: SortMode,
    /// Whether it sorts itself each time it is closed. `None` for an iron
    /// chest, which cannot.
    pub autosort: Option<bool>,
    /// What it holds, slot by slot: an item and how many, `None` for an
    /// empty slot.
    pub items: Vec<Option<(String, u16)>>,
}

/// Reads a technic chest from its node name and metadata. `None` if the
/// node is not one.
#[must_use]
pub fn chest(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Chest> {
    let rest = name.strip_prefix("technic:")?;
    let (material, rest) = ChestMaterial::ALL
        .iter()
        .find_map(|(prefix, material)| Some((*material, rest.strip_prefix(prefix)?)))?;
    let (lock, rest) = [
        ("locked_", ChestLock::Locked),
        ("protected_", ChestLock::Protected),
    ]
    .into_iter()
    .find_map(|(prefix, lock)| Some((lock, rest.strip_prefix(prefix)?)))
    .unwrap_or((ChestLock::Open, rest));
    let color = match rest.strip_prefix("chest")? {
        "" => None,
        color => {
            let color = color.strip_prefix('_')?;
            if material != ChestMaterial::Gold || !COLORS.contains(&color) {
                return None;
            }
            Some(color.to_string())
        }
    };
    let mode = usize::try_from(number(metadata, "sort_mode")).unwrap_or(0);
    Some(Chest {
        pos,
        material,
        lock,
        color,
        owner: field(metadata, "owner")
            .filter(|o| !o.is_empty())
            .map(str::to_string),
        label: plain(field(metadata, "infotext").unwrap_or("")),
        sort_mode: SortMode::ALL.get(mode).copied().unwrap_or(SortMode::Item),
        autosort: (material != ChestMaterial::Iron).then(|| number(metadata, "autosort") == 1),
        items: stacks(metadata, MAIN_LIST),
    })
}

impl<A: AuthProvider> Technic<'_, A> {
    /// The technic chest at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn chest(&self, pos: V3s16) -> Option<Chest> {
        self.read(pos, chest)
    }

    /// Sorts the chest at `pos` in its order, as its Sort button does, and
    /// waits until the client sees it sorted. [`ModError::NotAvailable`] if
    /// the client has no technic chest there.
    pub async fn sort_chest(&mut self, pos: V3s16) -> Result<Chest, ClientError> {
        self.known(pos, chest)?;
        self.press_in_chest(pos, "sort").await?;
        self.chest_changed(pos).await
    }

    /// Sets the order the chest at `pos` sorts in, as its sort mode button
    /// does, pressed until it shows `mode`. [`ModError::NotAvailable`] if the
    /// client has no technic chest there.
    pub async fn set_sort_mode(
        &mut self,
        pos: V3s16,
        mode: SortMode,
    ) -> Result<Chest, ClientError> {
        let mut current = self.known(pos, chest)?;
        for _ in 0..SortMode::ALL.len() {
            if current.sort_mode == mode {
                return Ok(current);
            }
            self.press_in_chest(pos, "sort_mode").await?;
            let before = current.sort_mode;
            current = self.wait_for(pos, chest, |c| c.sort_mode != before).await?;
        }
        Err(ModError::NoAnswer.into())
    }

    /// Turns sorting on closing on or off for the chest at `pos`.
    /// [`ModError::NotAvailable`] if the client has no technic chest there,
    /// or it is iron.
    pub async fn set_autosort(&mut self, pos: V3s16, on: bool) -> Result<Chest, ClientError> {
        let current = self.known(pos, chest)?;
        match current.autosort {
            None => Err(ModError::NotAvailable.into()),
            Some(now) if now == on => Ok(current),
            Some(_) => {
                self.press_in_chest(pos, "autosort").await?;
                self.wait_for(pos, chest, |c| c.autosort == Some(on)).await
            }
        }
    }

    /// Sets the label of the chest at `pos`, as a player does: they press
    /// the pencil, type it, and press the check mark.
    /// [`ModError::NotAvailable`] if the client has no technic chest there.
    pub async fn set_chest_label(&mut self, pos: V3s16, label: &str) -> Result<Chest, ClientError> {
        let current = self.known(pos, chest)?;
        if current.label == label {
            return Ok(current);
        }
        // the pencil puts a field for the label in the form
        self.press_in_chest(pos, "edit_infotext").await?;
        let editing = |s: &Session<A>| {
            s.node_formspec(pos)
                .is_some_and(|f| f.input_names().any(|n| n == "infotext"))
        };
        self.client
            .wait_until(ReplyTiming::default().limit, editing)
            .await?;
        let mut form = self.chest_form(pos)?;
        if !form.set_text("infotext", label) {
            return Err(ModError::NotAvailable.into());
        }
        let answer = form.press("save_infotext").ok_or(ModError::NotAvailable)?;
        self.client
            .send_node_fields(pos, NODE_FORM, &answer)
            .await?;
        self.wait_for(pos, chest, |c| c.label == label).await
    }

    /// Closes the chest at `pos`'s form, which sorts it if it sorts itself,
    /// and waits until the client sees it sorted then.
    /// [`ModError::NotAvailable`] if the client has no technic chest there.
    pub async fn close_chest(&mut self, pos: V3s16) -> Result<Chest, ClientError> {
        let current = self.known(pos, chest)?;
        let mut form = self.chest_form(pos)?;
        let answer = form.close();
        self.client
            .send_node_fields(pos, NODE_FORM, &answer)
            .await?;
        if current.autosort == Some(true) {
            self.chest_changed(pos).await
        } else {
            Ok(current)
        }
    }

    /// The form of the chest at `pos`. [`ModError::NotAvailable`] if the
    /// client has none.
    fn chest_form(&self, pos: V3s16) -> Result<Form, ClientError> {
        self.client
            .session()
            .node_formspec(pos)
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// Moves items between the chest at `pos` and the player as its quick
    /// move buttons do, as far as there is room, and waits until the client
    /// sees them moved. [`ModError::NotAvailable`] if the client has no
    /// silver, gold or mithril chest there; [`ModError::NoAnswer`] if there
    /// was something to move but no room for any of it.
    pub async fn quick_move(&mut self, pos: V3s16, how: QuickMove) -> Result<Chest, ClientError> {
        let current = self.known(pos, chest)?;
        if matches!(
            current.material,
            ChestMaterial::Iron | ChestMaterial::Copper
        ) {
            return Err(ModError::NotAvailable.into());
        }
        let main = |s: &Session<A>| {
            s.inventory()
                .list("main")
                .map(|l| l.items.clone())
                .unwrap_or_default()
        };
        let before = main(self.client.session());
        let in_chest = |name: &str| current.items.iter().flatten().any(|(n, _)| n == name);
        let (anything, button) = match how {
            QuickMove::AllToChest => (before.iter().any(|s| !s.is_empty()), "all_to_chest"),
            QuickMove::MatchingToChest => (
                before.iter().any(|s| !s.is_empty() && in_chest(&s.name)),
                "existing_to_chest",
            ),
            QuickMove::AllToPlayer => (current.items.iter().any(Option::is_some), "all_to_inv"),
        };
        if !anything {
            return Ok(current);
        }
        self.press_in_chest(pos, button).await?;
        self.chest_changed(pos).await?;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| main(s) != before)
            .await?;
        self.known(pos, chest)
    }

    /// Colors the gold chest at `pos` `color`, one of the 15 its form has
    /// (such as `dark_green`), or takes its color off with `None`, and waits
    /// until the client sees it. [`ModError::NotAvailable`] if the client has
    /// no gold chest there, or there is no such color.
    pub async fn set_chest_color(
        &mut self,
        pos: V3s16,
        color: Option<&str>,
    ) -> Result<Chest, ClientError> {
        let current = self.known(pos, chest)?;
        if current.material != ChestMaterial::Gold {
            return Err(ModError::NotAvailable.into());
        }
        // the buttons are numbered from 1, the 16th for no color
        let button = match color {
            None => COLORS.len() + 1,
            Some(color) => {
                COLORS
                    .iter()
                    .position(|c| *c == color)
                    .ok_or(ModError::NotAvailable)?
                    + 1
            }
        };
        if current.color.as_deref() == color {
            return Ok(current);
        }
        self.press_in_chest(pos, &format!("color_button{button}"))
            .await?;
        self.wait_for(pos, chest, |c| c.color.as_deref() == color)
            .await
    }

    /// Presses `button` in the form of the chest at `pos`.
    /// [`ModError::NotAvailable`] if the client has no form for it, or the
    /// form has no such button.
    async fn press_in_chest(&mut self, pos: V3s16, button: &str) -> Result<(), ClientError> {
        let mut form = self.chest_form(pos)?;
        let answer = form.press(button).ok_or(ModError::NotAvailable)?;
        self.client.send_node_fields(pos, NODE_FORM, &answer).await
    }

    /// Waits for the server to send the metadata of the chest at `pos`
    /// again, as it does when it sorts it even if nothing moves, until
    /// [`ReplyTiming::quiet`] passes with no more: a copy from before may
    /// come first. Gives the chest then.
    async fn chest_changed(&mut self, pos: V3s16) -> Result<Chest, ClientError> {
        self.client
            .settled(ReplyTiming::default(), |event| {
                matches!(event, Event::NodeMetadataChanged { pos: changed } if *changed == pos)
            })
            .await?;
        self.known(pos, chest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};

    const POS: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn metadata(fields: &[(&str, &str)], items: &[Option<(&str, u16)>]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata.inventory.set_list(InventoryList {
            name: "main".to_string(),
            width: 0,
            items: items
                .iter()
                .map(|i| i.map_or_else(ItemStack::empty, |(n, c)| ItemStack::new(n, c)))
                .collect(),
        });
        metadata
    }

    #[test]
    fn a_chests_node_and_metadata_give_what_it_is_and_holds() {
        let meta = metadata(
            &[("infotext", "Ores"), ("sort_mode", "1")],
            &[Some(("default:dirt", 5)), None, Some(("default:stick", 30))],
        );
        assert_eq!(
            chest(POS, "technic:iron_chest", &meta),
            Some(Chest {
                pos: POS,
                material: ChestMaterial::Iron,
                lock: ChestLock::Open,
                color: None,
                owner: None,
                label: "Ores".to_string(),
                sort_mode: SortMode::Quantity,
                autosort: None,
                items: vec![
                    Some(("default:dirt".to_string(), 5)),
                    None,
                    Some(("default:stick".to_string(), 30)),
                ],
            })
        );

        let meta = metadata(
            &[
                ("infotext", "Gold Locked Chest (owned by sam)"),
                ("owner", "sam"),
                ("autosort", "1"),
                ("sort_mode", "4"),
            ],
            &[],
        );
        let read = chest(POS, "technic:gold_locked_chest_dark_green", &meta).unwrap();
        assert_eq!(
            (read.material, read.lock, read.color.as_deref()),
            (ChestMaterial::Gold, ChestLock::Locked, Some("dark_green"))
        );
        assert_eq!(read.owner.as_deref(), Some("sam"));
        assert_eq!(read.label, "Gold Locked Chest (owned by sam)");
        assert_eq!(
            (read.sort_mode, read.autosort),
            (SortMode::Natural, Some(true))
        );

        // a new copper chest: sort by item, no sorting on closing
        let read = chest(POS, "technic:copper_protected_chest", &metadata(&[], &[])).unwrap();
        assert_eq!(
            (read.lock, read.sort_mode, read.autosort),
            (ChestLock::Protected, SortMode::Item, Some(false))
        );

        for name in [
            "default:chest",
            "technic:tin_chest",
            "technic:iron_chest_red",
            "technic:gold_chest_mauve",
        ] {
            assert_eq!(chest(POS, name, &meta), None, "{name}");
        }
    }
}
