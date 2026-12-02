//! The `3d_armor` mod.
//!
//! The armor a player wears is a detached inventory the mod makes for each
//! player, `<name>_armor`, with one list, `armor`. Putting a piece in with an
//! inventory action wears it, and taking it out takes it off, as a player
//! does by moving it in the inventory form. The totals (level, healing and so
//! on) are only shown on the mod's page of the inventory form, in
//! `minetest_game`'s (`sfinv`) or in `unified_inventory`'s, so reading them
//! opens that page.

use std::collections::BTreeMap;

use ferris_luanti_proto::formspec::{Element, Formspec, ListLocation};
use ferris_luanti_proto::inventory::{Inventory, InventoryAction, InventoryLocation};

use super::{ModError, flatten, plain};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::AuthProvider;

/// The list of worn pieces in the armor inventory.
pub const ARMOR_LIST: &str = "armor";

/// A piece of armor that is worn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worn {
    /// The slot of the armor list it is in, from 0.
    pub slot: usize,
    /// The item's name, such as `3d_armor:helmet_steel`.
    pub item: String,
    /// How worn it is, 0 to 65535 (0 is new).
    pub wear: u16,
}

/// What the armor page of the mod reports for the pieces that are worn.
#[derive(Debug, Clone, PartialEq)]
pub struct ArmorStats {
    /// The armor level: how much damage it takes off.
    pub level: f32,
    /// The healing it gives.
    pub heal: f32,
    /// Protection from fire; `None` when the server has none.
    pub fire: Option<f32>,
    /// Other figures the page shows, such as `Radiation`, by the page's
    /// word for them.
    pub other: Vec<(String, f32)>,
}

/// Where the armor page is among the tabs of the inventory form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmorTab {
    /// The field the tabs answer with.
    pub field: String,
    /// The armor page's number, counting from 1: what to answer with.
    pub number: usize,
    /// The tab that is open, counting from 1.
    pub open: usize,
}

/// The name of a player's armor inventory.
pub fn inventory_name(player: &str) -> String {
    format!("{player}_armor")
}

/// The pieces worn, from the armor inventory.
pub fn worn(armor: &Inventory) -> Vec<Worn> {
    let Some(list) = armor.list(ARMOR_LIST) else {
        return Vec::new();
    };
    list.items
        .iter()
        .enumerate()
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(slot, stack)| Worn {
            slot,
            item: stack.name.clone(),
            wear: stack.wear,
        })
        .collect()
}

/// The totals on the armor page. `None` if the form is not that page.
pub fn armor_stats(formspec: &str) -> Option<ArmorStats> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    // the page shows the armor inventory
    let shows_armor = elements.iter().any(|e| {
        matches!(e, Element::List {
            location: ListLocation::Inventory(InventoryLocation::Detached(name)),
            name: list,
            ..
        } if name.ends_with("_armor") && list == ARMOR_LIST)
    });
    if !shows_armor {
        return None;
    }
    let (mut level, mut heal, mut fire) = (None, None, None);
    let mut other = Vec::new();
    for element in elements {
        let Element::Label { text, .. } = element else {
            continue;
        };
        let text = plain(text);
        let Some((name, value)) = text.split_once(": ") else {
            continue;
        };
        let Ok(value) = value.trim().parse::<f32>() else {
            continue;
        };
        match name {
            "Level" => level = Some(value),
            "Heal" => heal = Some(value),
            "Fire" => fire = Some(value),
            _ => other.push((name.to_string(), value)),
        }
    }
    Some(ArmorStats {
        level: level?,
        heal: heal?,
        fire,
        other,
    })
}

/// The armor page's tab, in a form with tabs. `None` if there is none.
pub fn armor_tab(formspec: &str) -> Option<ArmorTab> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    elements.into_iter().find_map(|element| {
        let Element::TabHeader {
            name,
            captions,
            current,
            ..
        } = element
        else {
            return None;
        };
        let place = captions.iter().position(|c| plain(c) == "Armor")?;
        Some(ArmorTab {
            field: name.clone(),
            number: place + 1,
            open: *current,
        })
    })
}

/// The name of the button of `unified_inventory`'s armor page, if the form
/// has it. Pressing it opens the page.
pub fn armor_button(formspec: &str) -> Option<&'static str> {
    const NAME: &str = "armor";
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    elements
        .iter()
        .any(|e| matches!(e, Element::ImageButton { name, .. } if name == NAME))
        .then_some(NAME)
}

/// Which slots to move to wear `item`: from the `main` list to the first
/// free slot of the armor list.
fn plan_equip(
    main: &Inventory,
    armor: &Inventory,
    item: &str,
    slot: Option<usize>,
) -> Result<(u32, u32), ModError> {
    let worn = armor.list(ARMOR_LIST).ok_or(ModError::NotAvailable)?;
    let carried = main.list("main").ok_or(ModError::NotAvailable)?;
    let from = carried
        .items
        .iter()
        .position(|s| !s.is_empty() && s.name == item)
        .ok_or(ModError::NoItem)?;
    let to = match slot.and_then(|i| worn.items.get(i).map(|s| (i, s))) {
        // the slot for its part of the body, which is not to be swapped
        Some((i, taken)) => (taken.is_empty()).then_some(i).ok_or(ModError::NoRoom)?,
        None => worn
            .items
            .iter()
            .position(|s| s.is_empty())
            .ok_or(ModError::NoRoom)?,
    };
    Ok((from as u32, to as u32))
}

/// The slot of the armor list that is for a part of the body, from the
/// groups of the piece: head, torso, legs, feet, shield. `None` for what is
/// not a part of a set.
fn slot_of(groups: &BTreeMap<String, i16>) -> Option<usize> {
    const PARTS: [&str; 5] = [
        "armor_head",
        "armor_torso",
        "armor_legs",
        "armor_feet",
        "armor_shield",
    ];
    PARTS
        .iter()
        .position(|part| groups.get(*part).is_some_and(|&rating| rating > 0))
}

/// Which slots to move to take `item` off: from the armor list to the first
/// free slot of `main`.
fn plan_unequip(main: &Inventory, armor: &Inventory, item: &str) -> Result<(u32, u32), ModError> {
    let worn = armor.list(ARMOR_LIST).ok_or(ModError::NotAvailable)?;
    let carried = main.list("main").ok_or(ModError::NotAvailable)?;
    let from = worn
        .items
        .iter()
        .position(|s| !s.is_empty() && s.name == item)
        .ok_or(ModError::NoItem)?;
    let to = carried
        .items
        .iter()
        .position(|s| s.is_empty())
        .ok_or(ModError::NoRoom)?;
    Ok((from as u32, to as u32))
}

/// The mod's functions, from [`Client::armor`]. Wearing and taking off are
/// inventory actions and wait for the server's answer, at most
/// [`ReplyTiming::limit`]; the server says nothing when it refuses one (a
/// second helmet, say), which shows as [`ModError::NoAnswer`]. Events read
/// meanwhile still come from [`Client::next_event`].
#[derive(Debug)]
pub struct Armor<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> Armor<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    fn inventory(&self) -> String {
        inventory_name(&self.client.session().config().player_name)
    }

    /// The pieces worn. [`ModError::NotAvailable`] if the server has no
    /// armor inventory for the player: the mod is not there, or its
    /// inventory has not arrived yet.
    pub fn worn(&self) -> Result<Vec<Worn>, ModError> {
        let armor = self.inventory();
        let inventory = self.client.session().detached_inventory(&armor);
        Ok(worn(inventory.ok_or(ModError::NotAvailable)?))
    }

    /// Puts on the piece called `item` that the player carries (in `main`),
    /// in the slot for its part of the body (head, torso, legs, feet, shield,
    /// the first five), or in the first free one if it has none by its
    /// groups. The mod allows one piece for each part of the body: if
    /// its slot is taken, [`ModError::NoRoom`], and the one worn is to come
    /// off first.
    pub async fn equip(&mut self, item: &str, timing: ReplyTiming) -> Result<(), ClientError> {
        let armor = self.inventory();
        let session = self.client.session();
        let worn = session.detached_inventory(&armor);
        // the slot of its part of the body: `i3` keeps a slot for each, and
        // moves what is in the wrong one, or turns it away
        let slot = session
            .item_defs()
            .and_then(|defs| defs.get(item).ok().flatten())
            .and_then(|def| slot_of(&def.groups));
        let (from, to) = plan_equip(
            session.inventory(),
            worn.ok_or(ModError::NotAvailable)?,
            item,
            slot,
        )?;
        self.client
            .inventory_action(InventoryAction::Move {
                count: 1,
                from: InventoryLocation::CurrentPlayer,
                from_list: "main".into(),
                from_index: from,
                to: InventoryLocation::Detached(armor.clone()),
                to_list: ARMOR_LIST.into(),
                to_index: to,
            })
            .await?;
        let slot = to as usize;
        self.client
            .wait_until(timing.limit, |s| {
                let stack = s
                    .detached_inventory(&armor)
                    .and_then(|i| i.item(ARMOR_LIST, slot));
                stack.is_some_and(|stack| stack.name == item)
            })
            .await
    }

    /// Takes off the piece called `item`, into the first free slot of `main`.
    pub async fn unequip(&mut self, item: &str, timing: ReplyTiming) -> Result<(), ClientError> {
        let armor = self.inventory();
        let session = self.client.session();
        let worn = session.detached_inventory(&armor);
        let (from, to) = plan_unequip(
            session.inventory(),
            worn.ok_or(ModError::NotAvailable)?,
            item,
        )?;
        self.client
            .inventory_action(InventoryAction::Move {
                count: 1,
                from: InventoryLocation::Detached(armor.clone()),
                from_list: ARMOR_LIST.into(),
                from_index: from,
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".into(),
                to_index: to,
            })
            .await?;
        let slot = from as usize;
        self.client
            .wait_until(timing.limit, |s| {
                let stack = s
                    .detached_inventory(&armor)
                    .and_then(|i| i.item(ARMOR_LIST, slot));
                stack.is_some_and(|stack| stack.is_empty())
            })
            .await
    }

    /// The totals the mod reports for what is worn, read from its page of
    /// the inventory form: the page is opened, as a player clicks its tab or
    /// button. Two inventory forms have the page: `minetest_game`'s (`sfinv`,
    /// where it is the tab called `Armor`, and the tab that was open is put
    /// back after) and `unified_inventory`'s (where it is the button `armor`,
    /// and the page stays open, as it does after the other calls of
    /// [`UnifiedInventory`](super::unified_inventory::UnifiedInventory));
    /// with neither it is [`ModError::NotAvailable`]. A page that is open
    /// already is read as the server last sent it.
    pub async fn stats(&mut self, timing: ReplyTiming) -> Result<ArmorStats, ClientError> {
        let form = self.client.session().inventory_formspec().unwrap_or("");
        let Some(tab) = armor_tab(form) else {
            let button = armor_button(form).ok_or(ModError::NotAvailable)?;
            let form = self
                .client
                .inventory_form_after(&[(button, "")], timing, |f| armor_stats(f).is_some())
                .await?;
            return Ok(armor_stats(&form).ok_or(ModError::NotAvailable)?);
        };
        let number = tab.number.to_string();
        let form = self
            .client
            .inventory_form_after(&[(&tab.field, &number)], timing, |f| {
                armor_stats(f).is_some()
            })
            .await?;
        let stats = armor_stats(&form).ok_or(ModError::NotAvailable)?;
        if tab.open != tab.number {
            let open = tab.open.to_string();
            self.client
                .send_inventory_fields(&[(&tab.field, &open)])
                .await?;
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};

    /// What a server with `3d_armor` shows on its armor page, as it was sent
    /// (`\x1b` is the escape that marks the translations).
    fn page(level: &str, extra: &str) -> String {
        format!(
            "size[8,9.1]tabheader[0,0;sfinv_nav_tabs;\x1b(T@sfinv)Crafting\x1bE,\
             \x1b(T@mtg_craftguide)Recipes\x1bE,\x1b(T@3d_armor_sfinv)Armor\x1bE;3;true;false]\
             image[2.5,0;2,4;character_preview.png]\
             list[current_player;main;0.000000,4.700000;8.000000,1.000000;nil]\
             label[5,1;\x1b(T@3d_armor)Level\x1bE: {level}]\
             label[5,1.5;\x1b(T@3d_armor)Heal\x1bE: 0]\
             label[5,2;\x1b(T@3d_armor)Fire\x1bE: 0]{extra}\
             list[detached:probe1_armor;armor;0,0.5;2,3;]\
             listring[current_player;main]listring[detached:probe1_armor;armor]"
        )
    }

    /// `unified_inventory`'s armor page: its figures have two spaces after the
    /// colon, and its sidebar has the button for the page.
    const UI_PAGE: &str = "formspec_version[4]size[17.75,12.25]         image_button[0.85,0;0.75,0.75;ui_craftguide_icon.png;craftguide;]         image_button[7.65,0;0.75,0.75;inventory_plus_armor.png;armor;]         list[detached:probe3_armor;armor;0.43,0.73;2,3;]         label[6.0,0.9;(T@3d_armor_ui)LevelE: 10]         label[6.0,1.4;(T@3d_armor_ui)HealE:  2]         label[6.0,1.9;(T@3d_armor_ui)FireE:  0]";

    /// Another page of the same form: the crafting grid.
    const UI_CRAFT: &str = "formspec_version[4]size[17.75,12.25]         image_button[7.65,0;0.75,0.75;inventory_plus_armor.png;armor;]         list[current_player;craft;2.93,1.28;3,3;]";

    #[test]
    fn the_unified_inventory_page_is_read_and_its_button_found() {
        let stats = armor_stats(UI_PAGE).unwrap();
        assert_eq!(
            (stats.level, stats.heal, stats.fire),
            (10.0, 2.0, Some(0.0))
        );
        assert_eq!(armor_stats(UI_CRAFT), None);
        assert_eq!(armor_button(UI_PAGE), Some("armor"));
        assert_eq!(armor_button(UI_CRAFT), Some("armor"));
        // a form without the button, such as sfinv's
        assert_eq!(armor_button(CRAFTING), None);
        assert_eq!(armor_button(""), None);
        // some other button with the name in it is not the page's
        let other = "image_button[0,0;1,1;x.png;armor_stand;]";
        assert_eq!(armor_button(other), None);
    }

    /// The crafting page of the same form.
    const CRAFTING: &str = "size[8,9.1]tabheader[0,0;sfinv_nav_tabs;\x1b(T@sfinv)Crafting\x1bE,\
         \x1b(T@mtg_craftguide)Recipes\x1bE,\x1b(T@3d_armor_sfinv)Armor\x1bE;1;true;false]\
         list[current_player;craft;1.75,0.5;3,3;]list[current_player;craftpreview;5.75,1.5;1,1;]";

    fn list(name: &str, items: &[&str]) -> Inventory {
        let mut inventory = Inventory::new();
        inventory.set_list(InventoryList {
            name: name.into(),
            width: 0,
            items: items
                .iter()
                .map(|n| {
                    if n.is_empty() {
                        ItemStack::default()
                    } else {
                        ItemStack::new(*n, 1)
                    }
                })
                .collect(),
        });
        inventory
    }

    #[test]
    fn the_totals_are_read_from_the_armor_page() {
        let stats = armor_stats(&page("10", "")).unwrap();
        assert_eq!(
            stats,
            ArmorStats {
                level: 10.0,
                heal: 0.0,
                fire: Some(0.0),
                other: Vec::new()
            }
        );
        let more = "label[5,2.5;Radiation: 2.5]";
        let stats = armor_stats(&page("7.5", more)).unwrap();
        assert_eq!(stats.level, 7.5);
        assert_eq!(stats.other, vec![("Radiation".to_string(), 2.5)]);
    }

    #[test]
    fn other_pages_have_no_totals() {
        assert_eq!(armor_stats(CRAFTING), None);
        assert_eq!(armor_stats(""), None);
        // the page without its figures is not read as one with zeroes
        let bare = "list[detached:a_armor;armor;0,0.5;2,3;]";
        assert_eq!(armor_stats(bare), None);
    }

    #[test]
    fn the_armor_tab_is_found_by_its_name() {
        let tab = |number, open| ArmorTab {
            field: "sfinv_nav_tabs".into(),
            number,
            open,
        };
        assert_eq!(armor_tab(&page("0", "")), Some(tab(3, 3)));
        assert_eq!(armor_tab(CRAFTING), Some(tab(3, 1)));
        assert_eq!(armor_tab("size[8,9]"), None);
        let other = "tabheader[0,0;tabs;One,Two;1;true;false]";
        assert_eq!(armor_tab(other), None);
    }

    #[test]
    fn the_pieces_worn_are_listed_with_their_slots() {
        let mut armor = list(ARMOR_LIST, &["", "3d_armor:boots_steel", "", ""]);
        assert_eq!(
            worn(&armor),
            vec![Worn {
                slot: 1,
                item: "3d_armor:boots_steel".into(),
                wear: 0
            }]
        );
        armor.set_list(InventoryList {
            name: ARMOR_LIST.into(),
            width: 0,
            items: vec![ItemStack {
                wear: 300,
                ..ItemStack::new("3d_armor:helmet_wood", 1)
            }],
        });
        assert_eq!(worn(&armor)[0].wear, 300);
        assert!(worn(&Inventory::new()).is_empty());
    }

    #[test]
    fn a_piece_goes_from_the_inventory_to_the_first_free_slot() {
        let main = list("main", &["default:dirt", "", "3d_armor:helmet_steel"]);
        let armor = list(ARMOR_LIST, &["3d_armor:boots_steel", "", ""]);
        assert_eq!(
            plan_equip(&main, &armor, "3d_armor:helmet_steel", None),
            Ok((2, 1))
        );
        assert_eq!(
            plan_equip(&main, &armor, "3d_armor:helmet_wood", None),
            Err(ModError::NoItem)
        );
        let full = list(ARMOR_LIST, &["a", "b"]);
        assert_eq!(
            plan_equip(&main, &full, "3d_armor:helmet_steel", None),
            Err(ModError::NoRoom)
        );
        // no armor inventory at all: the mod is not there
        assert_eq!(
            plan_equip(&main, &Inventory::new(), "3d_armor:helmet_steel", None),
            Err(ModError::NotAvailable)
        );
    }

    #[test]
    fn a_piece_goes_to_the_slot_of_its_part_of_the_body_if_it_has_one() {
        let main = list("main", &["3d_armor:boots_steel"]);
        let armor = list(ARMOR_LIST, &["", "", "", "", "", ""]);
        // the boots are the fourth, whatever is free before it
        assert_eq!(
            plan_equip(&main, &armor, "3d_armor:boots_steel", Some(3)),
            Ok((0, 3))
        );
        // a slot that is taken is not swapped
        let worn = list(ARMOR_LIST, &["", "", "", "3d_armor:boots_wood"]);
        assert_eq!(
            plan_equip(&main, &worn, "3d_armor:boots_steel", Some(3)),
            Err(ModError::NoRoom)
        );
        // and one past the end of the list is not a slot: the first free
        let short = list(ARMOR_LIST, &["3d_armor:helmet_steel", ""]);
        assert_eq!(
            plan_equip(&main, &short, "3d_armor:boots_steel", Some(3)),
            Ok((0, 1))
        );
    }

    #[test]
    fn the_slot_follows_from_the_groups_of_the_item() {
        let groups = |names: &[(&str, i16)]| -> BTreeMap<String, i16> {
            names.iter().map(|&(n, v)| (n.to_string(), v)).collect()
        };
        assert_eq!(slot_of(&groups(&[("armor_head", 1)])), Some(0));
        assert_eq!(
            slot_of(&groups(&[("armor_torso", 1), ("armor_heal", 6)])),
            Some(1)
        );
        assert_eq!(slot_of(&groups(&[("armor_legs", 3)])), Some(2));
        assert_eq!(slot_of(&groups(&[("armor_feet", 1)])), Some(3));
        assert_eq!(slot_of(&groups(&[("armor_shield", 1)])), Some(4));
        // a group that is there but not set, and the groups that are not a part
        assert_eq!(slot_of(&groups(&[("armor_head", 0)])), None);
        assert_eq!(
            slot_of(&groups(&[("armor_heal", 6), ("flammable", 1)])),
            None
        );
        assert_eq!(slot_of(&BTreeMap::new()), None);
    }

    #[test]
    fn a_piece_goes_from_its_slot_to_the_first_free_place() {
        let main = list("main", &["default:dirt", "", ""]);
        let armor = list(ARMOR_LIST, &["", "3d_armor:boots_steel"]);
        assert_eq!(
            plan_unequip(&main, &armor, "3d_armor:boots_steel"),
            Ok((1, 1))
        );
        assert_eq!(
            plan_unequip(&main, &armor, "3d_armor:helmet_steel"),
            Err(ModError::NoItem)
        );
        let crowded = list("main", &["default:dirt"]);
        assert_eq!(
            plan_unequip(&crowded, &armor, "3d_armor:boots_steel"),
            Err(ModError::NoRoom)
        );
        assert_eq!(
            plan_unequip(&main, &Inventory::new(), "3d_armor:boots_steel"),
            Err(ModError::NotAvailable)
        );
    }
}
