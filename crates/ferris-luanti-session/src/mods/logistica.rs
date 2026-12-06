//! The machines of the `logistica` mod.
//!
//! Logistica connects machines by cables to a controller, making a network
//! that moves items only when something asks for them. A player reaches what
//! the network holds through an **access point**: its form lists every item
//! in the network's storage (mass storages, tool chests and supplier
//! chests), a page at a time, in a detached inventory of the player's own.
//! What it lists can be searched, filtered and sorted. The access point keeps
//! those settings, and the page, for everyone who opens it.
//!
//! An access point's **Easy Crafting** tab crafts from what the network
//! holds, once the access point has a crafting upgrade: it searches for
//! items, shows their recipes (which ingredients the network has, and how
//! many times it can craft one), and crafts into an output list of its own.
//! With the recursive upgrade it also crafts, first, the ingredients the
//! network lacks, one step at a time.
//! The access point keeps each player's tab, search and recipes until they
//! leave the server; [`Logistica::open_access_point`] and
//! [`Logistica::open_crafting`] switch to the tab they read.
//!
//! A **requester** keeps the inventory behind it (a chest, a furnace's fuel)
//! stocked from the network: each of its slots names an item and how many
//! to keep. The server sends every client what a requester is set to, in its
//! node metadata, so [`Logistica::requester`] reads it without opening it;
//! changing it uses its form.
//!
//! A **mass storage** holds up to eight kinds of item, a great many of each:
//! each slot is set to one item and holds only that. Its metadata gives what
//! each slot holds, how many the network must leave in it (its reserve) and
//! how many it pulls from suppliers (its demand), and its upgrades, so
//! [`Logistica::mass_storage`] reads it without opening it. Changing what
//! a slot holds or is set to, storing and taking items, picking the slot its
//! front shows, and its upgrades use its form and inventory.
//!
//! Each method right-clicks a machine or answers its form and waits for the
//! server's new form, at most [`ReplyTiming::limit`]. Events read meanwhile
//! still come from [`Client::next_event`].

use std::collections::HashMap;

use ferris_luanti_proto::formspec::{Element, Formspec, ListLocation, Submission};
use ferris_luanti_proto::inventory::{Inventory, InventoryAction, InventoryLocation, ItemStack};
use ferris_luanti_proto::message::PointedThing;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::{ModError, flatten, plain};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Keys};

/// The name of the access point's form.
const ACCESS_POINT_FORM: &str = "accesspoint_formspec";

/// The access point's list of the network's items, in its detached
/// inventory.
const ITEM_LIST: &str = "fake";

/// The access point's slot to put an item in, for the network.
const INSERT_LIST: &str = "isert";

/// The access point's button that puts the player's whole inventory in.
const DEPOSIT_ALL: &str = "dep_all";

/// The access point's search box, and the buttons that search and clear it.
const SEARCH_FIELD: &str = "srch_fld";
const SEARCH: &str = "search";
const CLEAR_SEARCH: &str = "clear";

/// The image an access point shows under the filter and the sort it uses,
/// and the one under each of the others.
const HIGHLIGHT: &str = "logistica_icon_highlight.png";
const NO_HIGHLIGHT: &str = "logistica_blank.png";

/// The name of a requester's form.
const REQUESTER_FORM: &str = "logistica_requester";

/// A requester's list of the items it asks for, one of each.
const REQUEST_LIST: &str = "filter";

/// How many slots a requester has.
const REQUEST_SLOTS: u32 = 8;

/// The prefix of a requester's metadata fields, and of its form's fields,
/// that give how many of each slot's item to keep; `reqamt1` is the first.
const REQUEST_AMOUNT: &str = "reqamt";

/// A requester's form button that saves the amounts.
const SAVE_REQUESTS: &str = "save_btn";

/// A requester's form button that switches it on or off.
const ON_OFF: &str = "on_off_btn";

/// A requester's form list of the lists it can fill, and the metadata field
/// that gives which one it fills.
const TARGET_PICKER: &str = "push_pick";
const TARGET_LIST: &str = "demtarlist";

/// The metadata field a machine is on in, when it is `1`.
const ON_FIELD: &str = "logonoff";

/// The name of a mass storage's form, and of the form for one of its slots.
const STORAGE_FORM: &str = "mass_storage_formspec";
const SLOT_FORM: &str = "mass_storage_slot_config";

/// The prefix of a mass storage's form buttons that open a slot's form;
/// `cfg_slot_1` is the first.
const CONFIGURE_SLOT: &str = "cfg_slot_";

/// A slot form's fields for the reserve and the demand, its checkbox for
/// crafting suppliers, and its button that saves them.
const RESERVE_FIELD: &str = "reserve";
const DEMAND_FIELD: &str = "demand";
const DEMAND_CRAFTING_FIELD: &str = "demand_crafting";
const SAVE_SLOT: &str = "save";

/// The upgrade that lets an access point craft from what the network holds,
/// on its Easy Crafting tab.
pub const AUTOCRAFTING_UPGRADE: &str = "logistica:autocrafting_upgrade";

/// The upgrade that lets an access point also craft, first, the
/// ingredients the network lacks.
pub const RECURSIVE_UPGRADE: &str = "logistica:autocrafting_recursive_upgrade";

/// The wireless access pad: a tool that opens the access point it is synced
/// to from afar, within its range.
pub const WIRELESS_ACCESS_PAD: &str = "logistica:wireless_access_pad";

/// A pad's item metadata fields for its range, in nodes, and the access
/// point it is synced to, as `l_<x>,<y>,<z>`.
const PAD_RANGE: &str = "log_range";
const PAD_ACCESS_POINT: &str = "logacptps";
const POSITION_PREFIX: &str = "l_";

/// The crystal a Wireless Upgrader takes two of for each upgrade.
pub const WIRELESS_CRYSTAL: &str = "logistica:wireless_crystal";

/// The name of a Wireless Upgrader's form; its lists for the two crystals
/// and for the item it upgrades, one slot each; and its button that
/// upgrades the item, which it shows once the waves match.
const UPGRADER_FORM: &str = "logistica_sync";
const CRYSTAL_LISTS: [&str; 2] = ["invc1", "invc2"];
const UPGRADED_LIST: &str = "upgr";
const APPLY: &str = "APPLY";

/// A Wireless Upgrader's metadata fields for each crystal's wave, its
/// frequency and its phase shift, and for the targets to tune them to.
const FREQUENCIES: [&str; 2] = ["crf1", "crf2"];
const SHIFTS: [&str; 2] = ["crs1", "crs2"];
const TARGET_FREQUENCIES: [&str; 2] = ["tarf1", "tarf2"];
const TARGET_SHIFTS: [&str; 2] = ["tars1", "tars2"];

/// A Wireless Upgrader's buttons that raise and lower each crystal's
/// frequency, and that shift its phase left. Shifting left goes up a step,
/// from the highest round to the lowest; shifting right goes down, but from
/// the lowest to a shift no target has, so it is never used.
const RAISE: [&str; 2] = ["FUP1", "FUP2"];
const LOWER: [&str; 2] = ["FDN1", "FDN2"];
const SHIFT_LEFT: [&str; 2] = ["SL1", "SL2"];

/// The lowest frequency, and the steps frequencies and shifts go in; there
/// are 12 shifts, from -3000 to 2500.
const FREQUENCY_MIN: i32 = 200;
const FREQUENCY_STEP: i32 = 50;
const SHIFT_STEP: i32 = 500;
const SHIFT_STEPS: i32 = 12;

/// A recursive upgrade's item metadata fields that a Wireless Upgrader sets,
/// a round each, and what it sets them to.
const SYNCED: [(&str, &str); 2] = [("synced1", "10"), ("synced2", "20")];

/// An access point's list for its crafting upgrade, one slot.
const AP_UPGRADE_LIST: &str = "ac_upg";

/// An access point's tabs, and the tabs of its Main list and Easy Crafting,
/// counting from 1.
const AP_TABS: &str = "ap_tab";
const MAIN_TAB: usize = 1;
const CRAFTING_TAB: usize = 4;

/// The crafting tab's search box and button; the prefix of its result
/// buttons, `ac_res_1` the first; and its buttons that turn the results'
/// pages.
const RECIPE_SEARCH_FIELD: &str = "ac_srch";
const RECIPE_SEARCH: &str = "ac_srch_go";
const RESULT: &str = "ac_res_";
const PREVIOUS_RESULTS: &str = "ac_res_p";
const NEXT_RESULTS: &str = "ac_res_n";

/// The prefix of the crafting tab's ingredient buttons, `ac_rcp_1` the
/// first; its buttons that turn to an item's other recipes; and its buttons
/// that go back and forward through the recipes shown.
const INGREDIENT: &str = "ac_rcp_";
const PREVIOUS_RECIPE: &str = "ac_rcp_p";
const NEXT_RECIPE: &str = "ac_rcp_n";
const HISTORY_BACK: &str = "ac_bk";
const HISTORY_FORWARD: &str = "ac_fw";

/// The crafting tab's checkbox that crafts from the player's inventory too.
const USE_PLAYER_INVENTORY: &str = "ac_plrinv";

/// The crafting tab's buttons that craft the recipe shown once, and up to
/// ten times.
const CRAFT_ONCE: &str = "ac_craft1";
const CRAFT_TEN: &str = "ac_craft10";

/// The crafting tab's list of what it crafted, in a detached inventory of
/// the access point's.
const OUTPUT_LIST: &str = "ac_output";

/// What the crafting tab's status says after crafting.
const CRAFTED: &str = "Crafted: ";

/// The crafting tab's buttons that plan a recursive craft and do one, and
/// the list of the plan's lines.
const CHECK_RECURSIVE: &str = "ac_rec_chk";
const CRAFT_RECURSIVE: &str = "ac_rec_cft";
const PLAN_LIST: &str = "ac_rec_tl";

/// What a recursive craft's plan says while it crafts.
const CRAFTING: &str = "Crafting: ";

/// An access point's metadata fields for the recursive craft it is doing:
/// the queue of crafts, empty when it is done; where it is in the queue;
/// and how many it has left of the current one.
const QUEUE: &str = "ac_queue";
const QUEUE_POS: &str = "ac_queue_pos";
const QUEUE_COUNT: &str = "ac_queue_cur_count";

/// The colors the crafting tab marks an ingredient the network has enough
/// of with, and one it lacks.
const HAVE_COLOR: &str = "#2255EE88";
const MISSING_COLOR: &str = "#EE333388";

/// Where the crafting tab's recipe grid starts, and how far apart its
/// slots are.
const GRID_X: f32 = 6.6;
const GRID_Y: f32 = 1.5;
const GRID_STEP: f32 = 1.1;

/// Where the crafting tab writes what the last craft did.
const STATUS_AT: (f32, f32) = (6.6, 5.9);

/// Where the crafting tab writes the name of the recipe it shows.
const RECIPE_NAME_AT: (f32, f32) = (6.6, 0.95);

/// The prefix of a mass storage's form buttons that pick the slot its
/// front shows, or with the one picked, none; `ico1` is the first.
const PICK_FRONT_IMAGE: &str = "ico";

/// The prefix of a mass storage's form buttons that open the form to swap
/// an upgrade, `swap_upg_1` the first; that form's name; and its slot to put
/// the new upgrade in.
const SWAP_UPGRADE: &str = "swap_upg_";
const SWAP_FORM: &str = "mass_storage_swap_formspec";
const SWAP_LIST: &str = "upgrade_swap";

/// The field a form is answered with when it is closed.
const QUIT: &str = "quit";

/// A mass storage's slot to put items in, which it moves to the slot for
/// them, and its form button that puts in all the player has a slot for.
const STORAGE_INPUT: &str = "main";
const STORE_ALL: &str = "deposit";

/// A mass storage's list of the item each slot holds, one of each; its list
/// of what it holds; and its list of upgrades.
const RESERVED_LIST: &str = "filter";
const STORAGE_LIST: &str = "storage";
const UPGRADE_LIST: &str = "upgrade";

/// How many slots a mass storage has.
const STORAGE_SLOTS: u32 = 8;

/// How many of its item a slot of a mass storage holds with no upgrades:
/// logistica's only mass storage, `logistica:mass_storage_basic`, holds
/// 1024.
const BASE_CAPACITY: u32 = 1024;

/// The prefixes of a mass storage's metadata fields for each slot (`1` is
/// the first): its reserve, its demand, and whether the demand includes
/// crafting suppliers (`1`).
const RESERVE: &str = "logresval";
const DEMAND: &str = "logdemandval";
const DEMAND_CRAFTING: &str = "logdemandcraft";

/// A mass storage's metadata field that gives the slot its front shows,
/// from 1, or 0 for none.
const FRONT_IMAGE: &str = "logimgpick";

/// A mass storage's metadata fields that give what its upgrades add to each
/// slot, and what they multiply that by (0 for none).
const UPGRADE_ADD: &str = "logstorupgr";
const UPGRADE_MULTIPLY: &str = "logstorupgrmult";

/// The metadata an access point puts on a listed stack whose count the
/// stack cannot show: a tool's, or one over 65535.
const COUNT_META: &str = "count_meta";

/// An item the network holds, as an access point lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkItem {
    /// The slot of the list it is shown in, counting from 0.
    pub slot: u32,
    /// The item's name, such as `default:cobble`.
    pub name: String,
    /// How many the network holds, in all its storage.
    pub count: u32,
    /// Whether `count` is rounded: the access point shows a count of 1000
    /// or more over 65535 as `1.5k` or `12M`.
    pub rounded: bool,
}

/// Which kind of item an access point lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Every item.
    All,
    /// Items that are nodes, which can be placed.
    Nodes,
    /// Craft items: neither nodes nor tools.
    CraftItems,
    /// Tools.
    Tools,
    /// Items that give light.
    Lights,
}

impl Filter {
    /// In the order the form shows them.
    const ALL: [Self; 5] = [
        Self::All,
        Self::Nodes,
        Self::CraftItems,
        Self::Tools,
        Self::Lights,
    ];

    fn button(self) -> &'static str {
        match self {
            Self::All => "filter_all",
            Self::Nodes => "filter_blk",
            Self::CraftItems => "filter_cft",
            Self::Tools => "filter_tol",
            Self::Lights => "filter_lig",
        }
    }
}

/// The order an access point lists items in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// By description, A to Z.
    Name,
    /// By item name, so by mod, A to Z.
    Mod,
    /// Most first.
    Count,
    /// Least worn first.
    Wear,
}

impl Sort {
    /// In the order the form shows them.
    const ALL: [Self; 4] = [Self::Name, Self::Mod, Self::Count, Self::Wear];

    fn button(self) -> &'static str {
        match self {
            Self::Name => "sort_name",
            Self::Mod => "sort_mod",
            Self::Count => "sort_cnt",
            Self::Wear => "sort_wer",
        }
    }
}

/// Which page of its list an access point is to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTurn {
    /// The first.
    First,
    /// The one before the page shown.
    Previous,
    /// The one after the page shown.
    Next,
    /// The last.
    Last,
}

impl PageTurn {
    fn button(self) -> &'static str {
        match self {
            Self::First => "frst",
            Self::Previous => "prev",
            Self::Next => "next",
            Self::Last => "last",
        }
    }
}

/// What an access point's form shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPoint {
    /// Where the access point is.
    pub pos: V3s16,
    /// The items on the page shown, in the order shown.
    pub items: Vec<NetworkItem>,
    /// The page shown, counting from 1.
    pub page: usize,
    /// How many pages there are: 0 when nothing is listed.
    pub pages: usize,
    /// Which kind of item it lists.
    pub filter: Filter,
    /// The order it lists them in.
    pub sort: Sort,
    /// What it searches for: text in the items' descriptions, or
    /// `group:<name>`. Empty for no search.
    pub search: String,
    /// What the access point says went wrong with the last thing done, such
    /// as no room in the network for what was put in.
    pub error: Option<String>,
    /// The detached inventory the items are listed in.
    inventory: String,
}

/// A wireless access pad the player has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pad {
    /// The slot of the player's main list it is in, counting from 0.
    pub slot: u32,
    /// How far from the access point it works, in nodes: 0 until a Wireless
    /// Upgrader gives it range, and it does nothing until then.
    pub range: u32,
    /// The access point it opens, if it is synced to one.
    pub synced_to: Option<V3s16>,
}

/// Reads a wireless access pad from its stack, in slot `slot`. `None` if
/// the stack is not a pad.
#[must_use]
pub fn pad(slot: u32, stack: &ItemStack) -> Option<Pad> {
    if stack.name != WIRELESS_ACCESS_PAD {
        return None;
    }
    let field = |name: &str| {
        stack
            .metadata
            .get(name)
            .and_then(|v| std::str::from_utf8(v).ok())
    };
    let synced_to = field(PAD_ACCESS_POINT)
        .and_then(|t| t.strip_prefix(POSITION_PREFIX))
        .and_then(|t| {
            let mut n = t.split(',').map(|n| n.trim().parse::<i16>().ok());
            let pos = V3s16 {
                x: n.next()??,
                y: n.next()??,
                z: n.next()??,
            };
            n.next().is_none().then_some(pos)
        });
    Some(Pad {
        slot,
        range: field(PAD_RANGE).and_then(|v| v.parse().ok()).unwrap_or(0),
        synced_to,
    })
}

/// The pad in slot `slot` of the main list of `inventory`, if it is one.
fn pad_in_slot(inventory: &Inventory, slot: u32) -> Option<Pad> {
    pad(slot, inventory.list("main")?.items.get(slot as usize)?)
}

/// How far a Wireless Upgrader has synchronized a recursive upgrade. An
/// access point opened through a wireless access pad crafts only with a
/// fully synchronized one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Synchronization {
    /// Not at all.
    None,
    /// One round of two.
    Partial,
    /// Both rounds.
    Full,
}

/// Reads how far a recursive upgrade is synchronized from its stack. `None`
/// if the stack is not a recursive upgrade.
#[must_use]
pub fn synchronization(stack: &ItemStack) -> Option<Synchronization> {
    if stack.name != RECURSIVE_UPGRADE {
        return None;
    }
    let set = |(name, value): (&str, &str)| {
        stack.metadata.get(name).map(Vec::as_slice) == Some(value.as_bytes())
    };
    Some(match (set(SYNCED[0]), set(SYNCED[1])) {
        (true, true) => Synchronization::Full,
        (true, false) => Synchronization::Partial,
        _ => Synchronization::None,
    })
}

/// A Wireless Upgrader's two waves, one for each crystal, as a frequency and
/// a phase shift each, and the two target waves. The waves match the
/// targets in either order; the shifts count only in hard mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Waves {
    current: [(i32, i32); 2],
    target: [(i32, i32); 2],
}

impl Waves {
    /// Reads the waves from a Wireless Upgrader's metadata, once both
    /// crystals are in and it has set targets.
    fn read(_pos: V3s16, metadata: &NodeMetadata) -> Option<Self> {
        let number = |name: &str| meta_field(metadata, name)?.trim().parse::<i32>().ok();
        let wave = |f: &str, s: &str| Some((number(f)?, number(s)?));
        let waves = Self {
            current: [
                wave(FREQUENCIES[0], SHIFTS[0])?,
                wave(FREQUENCIES[1], SHIFTS[1])?,
            ],
            target: [
                wave(TARGET_FREQUENCIES[0], TARGET_SHIFTS[0])?,
                wave(TARGET_FREQUENCIES[1], TARGET_SHIFTS[1])?,
            ],
        };
        // with a crystal out, the targets are 0
        (waves.target[0].0 >= FREQUENCY_MIN && waves.target[1].0 >= FREQUENCY_MIN).then_some(waves)
    }

    /// Reads the waves once the upgrader also holds an item to upgrade.
    fn ready(pos: V3s16, metadata: &NodeMetadata) -> Option<Self> {
        let (item, crystals) = upgrader_holds(pos, metadata)?;
        if item.is_none() || !crystals {
            return None;
        }
        Self::read(pos, metadata)
    }

    /// The buttons to press, in order, to tune the waves to the targets,
    /// pairing them in the order with the fewer presses (as given, if both
    /// take as many). `hard` counts the shifts.
    fn presses(&self, hard: bool) -> Vec<&'static str> {
        let steps = |(f, s): (i32, i32), (tf, ts): (i32, i32)| {
            let shifts = if hard {
                ((ts - s) / SHIFT_STEP).rem_euclid(SHIFT_STEPS)
            } else {
                0
            };
            ((tf - f) / FREQUENCY_STEP, shifts)
        };
        let plan = |order: [usize; 2]| {
            [
                steps(self.current[0], self.target[order[0]]),
                steps(self.current[1], self.target[order[1]]),
            ]
        };
        let count = |p: &[(i32, i32); 2]| p.iter().map(|(f, s)| f.abs() + s).sum::<i32>();
        let (given, swapped) = (plan([0, 1]), plan([1, 0]));
        let plan = if count(&swapped) < count(&given) {
            swapped
        } else {
            given
        };
        let mut presses = Vec::new();
        for (crystal, (frequency, shifts)) in plan.into_iter().enumerate() {
            let button = if frequency > 0 { RAISE } else { LOWER }[crystal];
            presses.extend(std::iter::repeat_n(
                button,
                frequency.unsigned_abs() as usize,
            ));
            presses.extend(std::iter::repeat_n(SHIFT_LEFT[crystal], shifts as usize));
        }
        presses
    }
}

/// Whether `formspec` has a button named `wanted`.
fn has_button(formspec: &str, wanted: &str) -> bool {
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    elements.iter().any(|e| {
        matches!(e, Element::ImageButton { name, .. } | Element::Button { name, .. } if name == wanted)
    })
}

/// Whether a Wireless Upgrader's lists are all empty, from its metadata.
/// `None` if the metadata is not a Wireless Upgrader's.
fn upgrader_empty(_pos: V3s16, metadata: &NodeMetadata) -> Option<bool> {
    metadata.inventory.list(UPGRADED_LIST)?;
    Some(
        CRYSTAL_LISTS
            .iter()
            .chain([&UPGRADED_LIST])
            .all(|list| item_names(metadata, list, 1)[0].is_none()),
    )
}

/// What a Wireless Upgrader holds to upgrade, from its metadata, and
/// whether both its crystals are in. `None` if the metadata is not a
/// Wireless Upgrader's.
fn upgrader_holds(_pos: V3s16, metadata: &NodeMetadata) -> Option<(Option<ItemStack>, bool)> {
    let item = metadata
        .inventory
        .list(UPGRADED_LIST)?
        .items
        .first()
        .filter(|s| !s.name.is_empty())
        .cloned();
    let crystals = CRYSTAL_LISTS
        .iter()
        .all(|list| item_names(metadata, list, 1)[0].is_some());
    Some((item, crystals))
}

/// Which way to go through a crafting tab's results, an item's recipes, or
/// the recipes it has shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The one before; from the first, the last (but history stops).
    Back,
    /// The one after; from the last, the first (but history stops).
    Forward,
}

/// How many times to craft a recipe: the crafting tab's two buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Batch {
    /// Once.
    One,
    /// Ten times, or as many as the network has what it takes for.
    Ten,
}

impl Batch {
    fn button(self) -> &'static str {
        match self {
            Self::One => CRAFT_ONCE,
            Self::Ten => CRAFT_TEN,
        }
    }

    fn times(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Ten => 10,
        }
    }
}

/// A stack in a crafting tab's output list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputStack {
    /// Its slot, counting from 0.
    pub slot: u32,
    /// The item's name.
    pub item: String,
    /// How many.
    pub count: u32,
}

/// An item a crafting tab's search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftResult {
    /// The item's name, such as `default:torch`.
    pub item: String,
    /// Its description, as the tab shows it.
    pub description: String,
}

/// One slot of a recipe a crafting tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingredient {
    /// The item it takes: for a group, the one the network has most of.
    pub item: String,
    /// The group it takes any item of, such as `wood`, if it takes a group.
    pub group: Option<String>,
    /// Whether the network has enough of it for one craft.
    pub have: bool,
}

/// The recipe a crafting tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownRecipe {
    /// The description of the item it makes.
    pub description: String,
    /// Which of the item's recipes it is, counting from 1.
    pub recipe: usize,
    /// How many recipes the item has.
    pub recipes: usize,
    /// How many times the network has what it takes, if the access point is
    /// on a network.
    pub can_craft: Option<u32>,
    /// Its 3 by 3 grid, row by row.
    pub grid: Vec<Option<Ingredient>>,
}

/// What an access point's Easy Crafting tab shows. It keeps all this for
/// each player, until they leave the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingTab {
    /// Where the access point is.
    pub pos: V3s16,
    /// Whether it has a crafting upgrade, without which it only searches.
    pub enabled: bool,
    /// What it searched for. It searches for 2 characters or more.
    pub search: String,
    /// What it found, on the page shown, at most 5.
    pub results: Vec<CraftResult>,
    /// The page of results shown, counting from 1; 0 with none.
    pub page: usize,
    /// How many pages of results there are.
    pub pages: usize,
    /// The recipe shown, if any.
    pub recipe: Option<ShownRecipe>,
    /// What the last thing done did, such as `Crafted: 4`.
    pub status: Option<String>,
    /// Whether it crafts from the player's inventory too.
    pub use_player_inventory: bool,
    /// Whether it can go back to a recipe shown before.
    pub can_go_back: bool,
    /// Whether it can go forward again, after going back.
    pub can_go_forward: bool,
    /// What it has crafted, for anyone to take: the access point keeps it,
    /// up to 12 stacks.
    pub output: Vec<OutputStack>,
    /// Whether it has the recursive upgrade, which crafts the ingredients
    /// the network lacks first.
    pub recursive: bool,
    /// What the last recursive check or craft said: the plan (`Will craft:
    /// <item> x<n>`, then what it takes from the network), what is missing
    /// (`NOT ENOUGH FOR: ...`), or how it ended (`Crafted: ...`, `Failed:
    /// ...`).
    pub plan: Vec<String>,
    /// The detached inventory the output is listed in.
    output_inventory: Option<String>,
}

impl CraftingTab {
    /// How many times the last craft crafted, if it crafted any.
    #[must_use]
    pub fn crafted(&self) -> Option<u32> {
        self.status
            .as_deref()?
            .strip_prefix(CRAFTED)?
            .trim()
            .parse()
            .ok()
    }
}

/// The stacks in an output list.
fn output_stacks(inventory: Option<&Inventory>) -> Vec<OutputStack> {
    inventory
        .and_then(|i| i.list(OUTPUT_LIST))
        .map(|l| {
            l.items
                .iter()
                .zip(0..)
                .filter(|(s, _)| !s.name.is_empty())
                .map(|(s, slot)| OutputStack {
                    slot,
                    item: s.name.clone(),
                    count: u32::from(s.count),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One of a requester's slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The item it asks for, if any.
    pub item: Option<String>,
    /// How many of it to keep in the target. 0 asks for none.
    pub amount: u32,
}

/// What a requester is set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requester {
    /// Where the requester is.
    pub pos: V3s16,
    /// Whether it is on: it asks for nothing while off.
    pub on: bool,
    /// The list it fills in the inventory behind it, such as `main` of a
    /// chest or `fuel` of a furnace.
    pub target_list: String,
    /// Its slots, in order.
    pub slots: Vec<Request>,
}

/// One of a mass storage's slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageSlot {
    /// The item it holds, if one is chosen. Only that item goes in.
    pub item: Option<String>,
    /// How many it holds.
    pub count: u32,
    /// How many the network leaves in it: it takes only what is over this.
    pub reserve: u32,
    /// How many it pulls from the network's suppliers to hold, 0 for none.
    pub demand: u32,
    /// Whether its demand also asks suppliers that craft.
    pub demand_crafting: bool,
}

/// What a mass storage holds and is set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MassStorage {
    /// Where the mass storage is.
    pub pos: V3s16,
    /// How many of its item each slot holds at most, with its upgrades.
    pub capacity: u32,
    /// Its slots, in order.
    pub slots: Vec<StorageSlot>,
    /// The slot (from 0) whose item its front shows, if any.
    pub front_image: Option<u32>,
    /// Its upgrade slots, in order: the upgrade in each, if any.
    pub upgrades: Vec<Option<String>>,
}

/// What one of a mass storage's slots is set to, to change it with
/// [`Logistica::set_storage_slot`]. The mass storage keeps a reserve or
/// demand of at most its capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotSettings {
    /// How many the network leaves in the slot.
    pub reserve: u32,
    /// How many to pull from suppliers, 0 for none.
    pub demand: u32,
    /// Whether to pull from suppliers that craft too.
    pub demand_crafting: bool,
}

/// The crafting upgrade in an access point, from its node metadata: `None`
/// if the metadata is not an access point's, else whether it has one.
#[allow(clippy::option_option)]
fn upgrade_of(_pos: V3s16, metadata: &NodeMetadata) -> Option<Option<String>> {
    metadata.inventory.list(AP_UPGRADE_LIST)?;
    item_names(metadata, AP_UPGRADE_LIST, 1).pop()
}

/// How many of `item` a mass storage holds, in all its slots.
fn stored(storage: &MassStorage, item: &str) -> u32 {
    storage
        .slots
        .iter()
        .filter(|s| s.item.as_deref() == Some(item))
        .map(|s| s.count)
        .sum()
}

/// The text of the metadata field `name`, if it has one.
fn meta_field<'m>(metadata: &'m NodeMetadata, name: &str) -> Option<&'m str> {
    metadata
        .fields
        .get(name)
        .and_then(|v| std::str::from_utf8(v).ok())
}

/// The number in the metadata field `name`, 0 if it has none.
fn meta_number(metadata: &NodeMetadata, name: &str) -> u32 {
    meta_field(metadata, name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// The names of the items in `list`, `None` for an empty slot, padded or cut
/// to `slots`.
fn item_names(metadata: &NodeMetadata, list: &str, slots: u32) -> Vec<Option<String>> {
    let items = metadata.inventory.list(list).map(|l| l.items.as_slice());
    (0..slots as usize)
        .map(|slot| {
            items
                .and_then(|i| i.get(slot))
                .filter(|s| !s.name.is_empty())
                .map(|s| s.name.clone())
        })
        .collect()
}

/// Reads what a requester is set to from its node metadata. `None` if the
/// metadata is not a requester's.
#[must_use]
pub fn requester(pos: V3s16, metadata: &NodeMetadata) -> Option<Requester> {
    metadata.inventory.list(REQUEST_LIST)?;
    let slots = item_names(metadata, REQUEST_LIST, REQUEST_SLOTS)
        .into_iter()
        .enumerate()
        .map(|(slot, item)| Request {
            item,
            amount: meta_number(metadata, &format!("{REQUEST_AMOUNT}{}", slot + 1)),
        })
        .collect();
    Some(Requester {
        pos,
        on: meta_number(metadata, ON_FIELD) > 0,
        target_list: meta_field(metadata, TARGET_LIST)
            .unwrap_or_default()
            .to_string(),
        slots,
    })
}

/// Reads what a mass storage holds and is set to from its node metadata.
/// `None` if the metadata is not a mass storage's.
#[must_use]
pub fn mass_storage(pos: V3s16, metadata: &NodeMetadata) -> Option<MassStorage> {
    let stored = metadata.inventory.list(STORAGE_LIST)?;
    let slots = item_names(metadata, RESERVED_LIST, STORAGE_SLOTS)
        .into_iter()
        .enumerate()
        .map(|(slot, item)| {
            let field = |prefix: &str| format!("{prefix}{}", slot + 1);
            StorageSlot {
                item,
                count: stored.items.get(slot).map_or(0, |s| u32::from(s.count)),
                reserve: meta_number(metadata, &field(RESERVE)),
                demand: meta_number(metadata, &field(DEMAND)),
                demand_crafting: meta_number(metadata, &field(DEMAND_CRAFTING)) == 1,
            }
        })
        .collect();
    let added = meta_number(metadata, UPGRADE_ADD);
    let multiplier = meta_number(metadata, UPGRADE_MULTIPLY).max(1);
    let upgrade_slots = metadata
        .inventory
        .list(UPGRADE_LIST)
        .map_or(0, |l| u32::try_from(l.items.len()).unwrap_or(u32::MAX));
    Some(MassStorage {
        pos,
        capacity: ((BASE_CAPACITY + added) * multiplier).min(u32::from(u16::MAX)),
        slots,
        front_image: meta_number(metadata, FRONT_IMAGE).checked_sub(1),
        upgrades: item_names(metadata, UPGRADE_LIST, upgrade_slots),
    })
}

/// How many of a listed item the network holds: the count the access point
/// wrote on the stack, else the stack's own.
fn listed_count(stack: &ItemStack) -> (u32, bool) {
    let Some(text) = stack
        .metadata
        .get(COUNT_META)
        .and_then(|v| std::str::from_utf8(v).ok())
        .filter(|t| !t.is_empty())
    else {
        return (u32::from(stack.count), false);
    };
    let (number, scale) = match text.strip_suffix('M') {
        Some(n) => (n, 1_000_000.0),
        None => match text.strip_suffix('k') {
            Some(n) => (n, 1_000.0),
            None => (text, 1.0),
        },
    };
    let value = number.parse::<f64>().unwrap_or(0.0) * scale;
    // a count is never negative, and rounded ones are far below u32::MAX
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = value.round() as u32;
    (count, scale > 1.0)
}

/// The name of the detached inventory an access point's form lists the
/// network's items in.
fn item_inventory(formspec: &str) -> Option<String> {
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    elements.iter().find_map(|e| match e {
        Element::List {
            location: ListLocation::Inventory(InventoryLocation::Detached(name)),
            name: list,
            ..
        } if list == ITEM_LIST => Some(name.clone()),
        _ => None,
    })
}

/// Reads an access point's form, with `detached` giving the player's
/// detached inventories. `None` if the form is not an access point's item
/// list.
pub fn access_point<'i>(
    pos: V3s16,
    formspec: &str,
    detached: impl Fn(&str) -> Option<&'i Inventory>,
) -> Option<AccessPoint> {
    let inventory = item_inventory(formspec)?;
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    let (page, pages) = elements.iter().find_map(|e| match e {
        Element::Label { text, .. } => {
            let text = plain(text);
            let (page, pages) = text.strip_prefix("Page: ")?.split_once(" / ")?;
            Some((page.trim().parse().ok()?, pages.trim().parse().ok()?))
        }
        _ => None,
    })?;
    let error = elements.iter().find_map(|e| match e {
        Element::Label { text, .. } => plain(text).strip_prefix("Error: ").map(str::to_string),
        _ => None,
    });
    // the filter images come first, then the sort images
    let highlights: Vec<bool> = elements
        .iter()
        .filter_map(|e| match e {
            Element::Image { texture, .. } if texture == HIGHLIGHT => Some(true),
            Element::Image { texture, .. } if texture == NO_HIGHLIGHT => Some(false),
            _ => None,
        })
        .collect();
    let (filters, sorts) = highlights.split_at_checked(Filter::ALL.len())?;
    let filter = Filter::ALL[filters.iter().position(|&h| h)?];
    let sort = Sort::ALL[sorts.iter().position(|&h| h)?];
    let search = elements.iter().find_map(|e| match e {
        Element::Field { name, default, .. } if name == SEARCH_FIELD => Some(default.clone()),
        _ => None,
    })?;
    let items = detached(&inventory)?
        .list(ITEM_LIST)?
        .items
        .iter()
        .zip(0..)
        .filter(|(s, _)| !s.name.is_empty())
        .map(|(s, slot)| {
            let (count, rounded) = listed_count(s);
            NetworkItem {
                slot,
                name: s.name.clone(),
                count,
                rounded,
            }
        })
        .collect();
    Some(AccessPoint {
        pos,
        items,
        page,
        pages,
        filter,
        sort,
        search,
        error,
        inventory,
    })
}

/// The tab an access point's form shows, counting from 1.
fn shown_tab(formspec: &str) -> Option<usize> {
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    elements.iter().find_map(|e| match e {
        Element::TabHeader { name, current, .. } if name == AP_TABS => Some(*current),
        _ => None,
    })
}

/// Whether `pos` is at `at`, as near as a form writes it.
fn is_at(pos: ferris_luanti_proto::formspec::Pos, at: (f32, f32)) -> bool {
    (pos.x - at.0).abs() < 0.01 && (pos.y - at.1).abs() < 0.01
}

/// The two numbers of a label `<prefix><a> / <b>`.
fn fraction(text: &str, prefix: &str) -> Option<(usize, usize)> {
    let (a, b) = text.strip_prefix(prefix)?.split_once(" / ")?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// The slot of the recipe grid at `pos`, counting from 0, row by row.
fn grid_slot(pos: ferris_luanti_proto::formspec::Pos) -> Option<usize> {
    let column = ((pos.x - GRID_X) / GRID_STEP).round();
    let row = ((pos.y - GRID_Y) / GRID_STEP).round();
    // the grid is 3 by 3: both are small whole numbers
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    ((0.0..3.0).contains(&column) && (0.0..3.0).contains(&row))
        .then(|| row as usize * 3 + column as usize)
}

/// Reads an access point's Easy Crafting tab from its form, and its output
/// list from the detached inventory `detached` gives for a name. `None` if
/// the form shows another tab.
#[must_use]
pub fn crafting_tab<'i>(
    pos: V3s16,
    formspec: &str,
    detached: impl Fn(&str) -> Option<&'i Inventory>,
) -> Option<CraftingTab> {
    if shown_tab(formspec)? != CRAFTING_TAB {
        return None;
    }
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    let labels: Vec<(ferris_luanti_proto::formspec::Pos, String)> = elements
        .iter()
        .filter_map(|e| match e {
            Element::Label { pos, text, .. } => Some((*pos, plain(text))),
            _ => None,
        })
        .collect();
    let label_at = |at| {
        labels
            .iter()
            .find(|(p, _)| is_at(*p, at))
            .map(|(_, t)| t.clone())
    };
    let label_with = |prefix: &str| labels.iter().find_map(|(_, t)| fraction(t, prefix));

    // each result is an item image, then its button
    let mut results = Vec::new();
    let mut last_image = None;
    for element in &elements {
        match element {
            Element::ItemImage { item, pos, .. } if pos.x < GRID_X - 1.0 => {
                last_image = Some(item.clone());
            }
            Element::Button { name, label, .. }
                if name
                    .strip_prefix(RESULT)
                    .is_some_and(|n| n.parse::<usize>().is_ok()) =>
            {
                if let Some(item) = last_image.take() {
                    results.push(CraftResult {
                        item,
                        description: plain(label),
                    });
                }
            }
            _ => {}
        }
    }
    let (page, pages) = label_with("Page ").unwrap_or((0, 0));
    let output_inventory = elements.iter().find_map(|e| match e {
        Element::List {
            location: ListLocation::Inventory(InventoryLocation::Detached(name)),
            name: list,
            ..
        } if list == OUTPUT_LIST => Some(name.clone()),
        _ => None,
    });

    // each ingredient is a colored box, then its item; a group's has a
    // tooltip naming the group
    let mut grid: Vec<Option<Ingredient>> = vec![None; 9];
    let mut have = None;
    let mut last_slot = None;
    for element in &elements {
        match element {
            Element::Box { color, .. } if color == HAVE_COLOR || color == MISSING_COLOR => {
                have = Some(color == HAVE_COLOR);
            }
            Element::ItemImageButton { item, pos, .. } | Element::ItemImage { item, pos, .. } => {
                if let (Some(slot), Some(have)) = (grid_slot(*pos), have.take()) {
                    grid[slot] = Some(Ingredient {
                        item: item.clone(),
                        group: None,
                        have,
                    });
                    last_slot = Some(slot);
                }
            }
            Element::Tooltip { text, .. } => {
                if let (Some(group), Some(slot)) = (plain(text).strip_prefix("group:"), last_slot)
                    && let Some(ingredient) = grid[slot].as_mut()
                {
                    ingredient.group = Some(group.to_string());
                }
            }
            _ => {}
        }
    }
    let recipe = label_with("Recipe ").map(|(recipe, recipes)| ShownRecipe {
        description: label_at(RECIPE_NAME_AT).unwrap_or_default(),
        recipe,
        recipes,
        can_craft: labels
            .iter()
            .find_map(|(_, t)| t.strip_prefix("Can craft: ")?.trim().parse().ok()),
        grid,
    });
    let button = |wanted: &str| {
        elements.iter().any(|e| {
            matches!(e, Element::ImageButton { name, .. } | Element::Button { name, .. } if name == wanted)
        })
    };
    Some(CraftingTab {
        pos,
        enabled: !labels.iter().any(|(_, t)| {
            t.starts_with("Insert Autocrafting Upgrade") || t.starts_with("Easy Crafting via")
        }),
        search: elements
            .iter()
            .find_map(|e| match e {
                Element::Field { name, default, .. } if name == RECIPE_SEARCH_FIELD => {
                    Some(default.clone())
                }
                _ => None,
            })
            .unwrap_or_default(),
        results,
        page,
        pages,
        recipe,
        status: label_at(STATUS_AT),
        use_player_inventory: elements.iter().any(|e| {
            matches!(e, Element::Checkbox { name, selected: true, .. } if name == USE_PLAYER_INVENTORY)
        }),
        can_go_back: button(HISTORY_BACK),
        can_go_forward: button(HISTORY_FORWARD),
        output: output_stacks(output_inventory.as_deref().and_then(&detached)),
        output_inventory,
        recursive: button(CHECK_RECURSIVE),
        plan: elements
            .iter()
            .find_map(|e| match e {
                Element::TextList { name, items, .. } if name == PLAN_LIST => {
                    Some(items.iter().map(|i| plain(i)).collect())
                }
                _ => None,
            })
            .unwrap_or_default(),
    })
}

/// What to send an access point.
enum Ask<'b> {
    /// An inventory change, such as taking from its list.
    Action(InventoryAction),
    /// A press of the button of this name, with these fields.
    Press(&'b str, &'b [(&'b str, &'b str)]),
}

/// What the `logistica` mod offers; see the [module](self). Get it from
/// [`Client::logistica`].
#[derive(Debug)]
pub struct Logistica<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> Logistica<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    /// Opens the access point at `pos` (with a right click, so it must be in
    /// reach) and reads its list of the network's items.
    pub async fn open_access_point(&mut self, pos: V3s16) -> Result<AccessPoint, ClientError> {
        self.open_access_point_with(pos, ReplyTiming::default())
            .await
    }

    /// [`open_access_point`](Self::open_access_point), waiting as `timing`
    /// says.
    pub async fn open_access_point_with(
        &mut self,
        pos: V3s16,
        timing: ReplyTiming,
    ) -> Result<AccessPoint, ClientError> {
        let before = self.listed();
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        self.client.place(pos, above).await?;
        let form = self
            .client
            .shown_form(ACCESS_POINT_FORM, timing, |_| true)
            .await?;
        let form = self.show_tab(form, MAIN_TAB, timing).await?;
        self.read_access_point(pos, &form, &before, timing).await
    }

    /// Opens the Easy Crafting tab of the access point at `pos` (with a
    /// right click, so it must be in reach).
    pub async fn open_crafting(&mut self, pos: V3s16) -> Result<CraftingTab, ClientError> {
        let timing = ReplyTiming::default();
        let form = self.open(pos, ACCESS_POINT_FORM).await?;
        let form = self.show_tab(form, CRAFTING_TAB, timing).await?;
        self.read_crafting(pos, &form)
    }

    /// Opens the access point the pad in slot `slot` of the player's main
    /// list is synced to, from wherever the player is within the pad's
    /// range, as [`open_access_point`](Self::open_access_point) does: the
    /// player holds the pad and right-clicks the air. The pad must be in the
    /// hotbar. [`ModError::NoItem`] if the slot holds no pad;
    /// [`ModError::NotAvailable`] if the pad has no range, is synced to
    /// nothing, or is out of range.
    pub async fn open_access_point_with_pad(
        &mut self,
        slot: u32,
    ) -> Result<AccessPoint, ClientError> {
        let timing = ReplyTiming::default();
        let before = self.listed();
        let (pos, form) = self.open_with_pad(slot, timing).await?;
        let form = self.show_tab(form, MAIN_TAB, timing).await?;
        self.read_access_point(pos, &form, &before, timing).await
    }

    /// Opens the Easy Crafting tab of the access point the pad in slot
    /// `slot` is synced to, as
    /// [`open_access_point_with_pad`](Self::open_access_point_with_pad)
    /// does. Through a pad the tab only works if the access point has a
    /// recursive upgrade synchronized in a Wireless Upgrader; else it is
    /// not [`enabled`](CraftingTab::enabled).
    pub async fn open_crafting_with_pad(&mut self, slot: u32) -> Result<CraftingTab, ClientError> {
        let timing = ReplyTiming::default();
        let (pos, form) = self.open_with_pad(slot, timing).await?;
        let form = self.show_tab(form, CRAFTING_TAB, timing).await?;
        self.read_crafting(pos, &form)
    }

    /// Holds the pad in slot `slot`, right-clicks the air with it and waits
    /// for the access point's form; gives where the access point is and
    /// the form.
    async fn open_with_pad(
        &mut self,
        slot: u32,
        timing: ReplyTiming,
    ) -> Result<(V3s16, String), ClientError> {
        let pad = self.pad_in(slot)?;
        let pos = pad
            .synced_to
            .filter(|_| pad.range > 0)
            .ok_or(ModError::NotAvailable)?;
        let player = self
            .client
            .session()
            .player()
            .position()
            .ok_or(ModError::NotAvailable)?;
        let distance = ((player.x - f32::from(pos.x)).powi(2)
            + (player.y - f32::from(pos.y)).powi(2)
            + (player.z - f32::from(pos.z)).powi(2))
        .sqrt();
        // the pad's range is far below where f32 loses whole numbers
        #[allow(clippy::cast_precision_loss)]
        if distance > pad.range as f32 {
            return Err(ModError::NotAvailable.into());
        }
        let wield = u16::try_from(slot).map_err(|_| ModError::NoItem)?;
        self.client.set_wield_index(wield).await?;
        self.client.activate().await?;
        let form = self
            .client
            .shown_form(ACCESS_POINT_FORM, timing, |_| true)
            .await?;
        Ok((pos, form))
    }

    /// Ticks or clears the crafting tab's "Also use player inventory", so
    /// crafting takes from the player's main list what the network lacks.
    /// The access point keeps it for the player.
    pub async fn set_use_player_inventory(
        &mut self,
        tab: &CraftingTab,
        on: bool,
    ) -> Result<CraftingTab, ClientError> {
        if tab.use_player_inventory == on {
            return Ok(tab.clone());
        }
        let on = if on { "true" } else { "false" };
        self.ask_crafting(tab, &[(USE_PLAYER_INVENTORY, on)]).await
    }

    /// Crafts the recipe `tab` shows, `batch` times or as many as there is
    /// what it takes for, into the output list, and waits until the client
    /// sees it there. [`CraftingTab::crafted`] gives how many times;
    /// [`CraftingTab::status`] says why it crafted none.
    /// [`ModError::NotAvailable`] if the access point has no crafting
    /// upgrade; [`ModError::NoRecipe`] if it shows no recipe.
    pub async fn craft_shown(
        &mut self,
        tab: &CraftingTab,
        batch: Batch,
    ) -> Result<CraftingTab, ClientError> {
        if !tab.enabled {
            return Err(ModError::NotAvailable.into());
        }
        if tab.recipe.is_none() {
            return Err(ModError::NoRecipe.into());
        }
        self.ask_crafting(tab, &[(batch.button(), "")]).await
    }

    /// Crafts `item` `times` times, or as many as there is what it takes
    /// for, with its first recipe, on the Easy Crafting tab of the access
    /// point at `pos`: opens it, finds the item, and crafts ten at a time,
    /// then one at a time. Gives the tab and how many times it crafted.
    /// [`ModError::NoRecipe`] if the access point finds no recipe for
    /// `item`; [`ModError::NotAvailable`] if it has no crafting upgrade.
    pub async fn craft(
        &mut self,
        pos: V3s16,
        item: &str,
        times: u32,
    ) -> Result<(CraftingTab, u32), ClientError> {
        let tab = self.open_crafting(pos).await?;
        if !tab.enabled {
            return Err(ModError::NotAvailable.into());
        }
        let mut tab = self.find_recipe(&tab, item).await?;
        let mut crafted = 0;
        while crafted < times {
            let batch = if times - crafted >= 10 {
                Batch::Ten
            } else {
                Batch::One
            };
            tab = self.craft_shown(&tab, batch).await?;
            let made = tab.crafted().unwrap_or(0);
            crafted += made;
            if made < batch.times() {
                break;
            }
        }
        Ok((tab, crafted))
    }

    /// Takes `count` items from slot `slot` (from 0) of the crafting tab's
    /// output list, or all it holds if less, into the player's main list,
    /// and waits until the client sees them go. [`ModError::NoItem`] if the
    /// slot is empty.
    pub async fn take_output(
        &mut self,
        tab: &CraftingTab,
        slot: u32,
        count: u16,
    ) -> Result<CraftingTab, ClientError> {
        let inventory = tab.output_inventory.clone().ok_or(ModError::NotAvailable)?;
        let held = tab
            .output
            .iter()
            .find(|s| s.slot == slot)
            .ok_or(ModError::NoItem)?
            .count;
        let before = tab.output.clone();
        let action = InventoryAction::MoveSomewhere {
            count: count.min(u16::try_from(held).unwrap_or(u16::MAX)),
            from: InventoryLocation::Detached(inventory.clone()),
            from_list: OUTPUT_LIST.to_string(),
            from_index: slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        Ok(CraftingTab {
            output: self.wait_for_output(&inventory, &before).await?,
            ..tab.clone()
        })
    }

    /// Plans a recursive craft of the recipe `tab` shows, once, and gives
    /// the plan in [`CraftingTab::plan`]. [`ModError::NotAvailable`] if the
    /// access point has no recursive upgrade.
    pub async fn check_recursive(&mut self, tab: &CraftingTab) -> Result<CraftingTab, ClientError> {
        if !tab.recursive {
            return Err(ModError::NotAvailable.into());
        }
        self.ask_crafting(tab, &[(CHECK_RECURSIVE, "")]).await
    }

    /// Crafts the recipe `tab` shows once, crafting the ingredients the
    /// network lacks first, one step of the plan at a time. Waits as long
    /// as the craft goes on, then opens the tab again (with a right click,
    /// so the access point must be in reach) to read how it ended, in
    /// [`CraftingTab::plan`]; what it made is in the output list.
    /// [`ModError::NotAvailable`] if the access point has no recursive
    /// upgrade; [`ModError::NoAnswer`] if the craft stops for longer than
    /// [`ReplyTiming::limit`].
    pub async fn craft_recursive(&mut self, tab: &CraftingTab) -> Result<CraftingTab, ClientError> {
        if !tab.recursive {
            return Err(ModError::NotAvailable.into());
        }
        let pos = tab.pos;
        let read = self.ask_crafting(tab, &[(CRAFT_RECURSIVE, "")]).await?;
        if !read.plan.first().is_some_and(|l| l.starts_with(CRAFTING)) {
            // it found it could not
            return Ok(read);
        }
        let inventory = read
            .output_inventory
            .clone()
            .ok_or(ModError::NotAvailable)?;
        let output_before = read.output.clone();
        // the queue, as the client sees it, and the output list
        let state = |s: &crate::session::Session<A>| {
            let field = |name| {
                s.world()
                    .metadata(pos)
                    .and_then(|m| meta_field(m, name))
                    .unwrap_or_default()
                    .to_string()
            };
            (
                field(QUEUE),
                field(QUEUE_POS),
                field(QUEUE_COUNT),
                output_stacks(s.detached_inventory(&inventory)),
            )
        };
        let mut seen_queue = false;
        loop {
            let now = state(self.client.session());
            seen_queue |= !now.0.is_empty();
            if now.3 != output_before || (seen_queue && now.0.is_empty()) {
                break;
            }
            self.client
                .wait_until(ReplyTiming::default().limit, |s| state(s) != now)
                .await?;
        }
        self.open_crafting(pos).await
    }

    /// Searches the crafting tab for `item` by the words of its name, turns
    /// the pages of results until one is `item`, and shows its recipe.
    /// [`ModError::NoRecipe`] if none is.
    async fn find_recipe(
        &mut self,
        tab: &CraftingTab,
        item: &str,
    ) -> Result<CraftingTab, ClientError> {
        let words = item.replace([':', '_'], " ");
        let mut tab = self.search_recipes(tab, &words).await?;
        for _ in 0..tab.pages.max(1) {
            if let Some(index) = tab.results.iter().position(|r| r.item == item) {
                return self.pick_result(&tab, index).await;
            }
            if tab.pages <= 1 {
                break;
            }
            tab = self.turn_results(&tab, Step::Forward).await?;
        }
        Err(ModError::NoRecipe.into())
    }

    /// Waits until the output list in the detached inventory `inventory`
    /// is not `before`, at most [`ReplyTiming::limit`], and gives it.
    async fn wait_for_output(
        &mut self,
        inventory: &str,
        before: &[OutputStack],
    ) -> Result<Vec<OutputStack>, ClientError> {
        let read = |s: &crate::session::Session<A>| output_stacks(s.detached_inventory(inventory));
        self.client
            .wait_until(ReplyTiming::default().limit, |s| read(s) != before)
            .await?;
        Ok(read(self.client.session()))
    }

    /// Reads the crafting tab from `form`, with the output list the client
    /// has.
    fn read_crafting(&self, pos: V3s16, form: &str) -> Result<CraftingTab, ClientError> {
        let session = self.client.session();
        crafting_tab(pos, form, |name| session.detached_inventory(name))
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// Searches the crafting tab `tab` shows for items whose description,
    /// or name, has words that start with each word of `text`: `"default
    /// torch"` finds `default:torch`.
    pub async fn search_recipes(
        &mut self,
        tab: &CraftingTab,
        text: &str,
    ) -> Result<CraftingTab, ClientError> {
        self.ask_crafting(tab, &[(RECIPE_SEARCH, ""), (RECIPE_SEARCH_FIELD, text)])
            .await
    }

    /// Turns the crafting tab's page of results.
    pub async fn turn_results(
        &mut self,
        tab: &CraftingTab,
        step: Step,
    ) -> Result<CraftingTab, ClientError> {
        let button = match step {
            Step::Back => PREVIOUS_RESULTS,
            Step::Forward => NEXT_RESULTS,
        };
        self.ask_crafting(tab, &[(button, "")]).await
    }

    /// Shows the recipe of result `index` (from 0) of the page `tab` shows.
    /// [`ModError::NoItem`] if it has no such result.
    pub async fn pick_result(
        &mut self,
        tab: &CraftingTab,
        index: usize,
    ) -> Result<CraftingTab, ClientError> {
        if index >= tab.results.len() {
            return Err(ModError::NoItem.into());
        }
        let button = format!("{RESULT}{}", index + 1);
        self.ask_crafting(tab, &[(&button, "")]).await
    }

    /// Turns to the shown item's next or previous recipe.
    pub async fn turn_recipe(
        &mut self,
        tab: &CraftingTab,
        step: Step,
    ) -> Result<CraftingTab, ClientError> {
        let button = match step {
            Step::Back => PREVIOUS_RECIPE,
            Step::Forward => NEXT_RECIPE,
        };
        self.ask_crafting(tab, &[(button, "")]).await
    }

    /// Shows the recipe of the ingredient in slot `slot` (from 0, row by
    /// row) of the recipe `tab` shows. [`ModError::NoItem`] if the slot is
    /// empty or takes a group, which has no one recipe.
    pub async fn pick_ingredient(
        &mut self,
        tab: &CraftingTab,
        slot: usize,
    ) -> Result<CraftingTab, ClientError> {
        let picked = tab
            .recipe
            .as_ref()
            .and_then(|r| r.grid.get(slot))
            .and_then(Option::as_ref)
            .is_some_and(|i| i.group.is_none());
        if !picked {
            return Err(ModError::NoItem.into());
        }
        let button = format!("{INGREDIENT}{}", slot + 1);
        self.ask_crafting(tab, &[(&button, "")]).await
    }

    /// Goes back to the recipe shown before, or forward again.
    /// [`ModError::NoItem`] if there is none that way.
    pub async fn step_history(
        &mut self,
        tab: &CraftingTab,
        step: Step,
    ) -> Result<CraftingTab, ClientError> {
        let (button, can) = match step {
            Step::Back => (HISTORY_BACK, tab.can_go_back),
            Step::Forward => (HISTORY_FORWARD, tab.can_go_forward),
        };
        if !can {
            return Err(ModError::NoItem.into());
        }
        self.ask_crafting(tab, &[(button, "")]).await
    }

    /// Answers the crafting tab `tab` shows with `fields`, which the access
    /// point answers with its form again, and reads that.
    async fn ask_crafting(
        &mut self,
        tab: &CraftingTab,
        fields: &[(&str, &str)],
    ) -> Result<CraftingTab, ClientError> {
        let fields: Vec<(&str, String)> =
            fields.iter().map(|(k, v)| (*k, (*v).to_string())).collect();
        self.send(ACCESS_POINT_FORM, &fields).await?;
        let timing = ReplyTiming::default();
        let form = self
            .client
            .shown_form(ACCESS_POINT_FORM, timing, |_| true)
            .await?;
        let read = self.read_crafting(tab.pos, &form)?;
        // what it crafted comes in the output list after the form, at the
        // end of the server's step
        if read.crafted().is_some_and(|n| n > 0)
            && let Some(inventory) = read.output_inventory.clone()
        {
            self.wait_for_output(&inventory, &tab.output).await?;
            return self.read_crafting(tab.pos, &form);
        }
        Ok(read)
    }

    /// Switches the access point's form, `form`, to tab `tab` unless it
    /// shows it, and gives the form that shows it. The access point keeps
    /// each player's tab until they leave.
    async fn show_tab(
        &mut self,
        form: String,
        tab: usize,
        timing: ReplyTiming,
    ) -> Result<String, ClientError> {
        if shown_tab(&form) == Some(tab) {
            return Ok(form);
        }
        self.send(ACCESS_POINT_FORM, &[(AP_TABS, tab.to_string())])
            .await?;
        self.client
            .shown_form(ACCESS_POINT_FORM, timing, |_| true)
            .await
    }

    /// Takes up to `count` of `item` out of the network, into the player's
    /// inventory, from the access point `ap` shows (which must still be the
    /// form open), and reads its list again. The access point gives at most
    /// a stack at a time; [`ModError::NoItem`] if it does not list `item`.
    pub async fn take(
        &mut self,
        ap: &AccessPoint,
        item: &str,
        count: u16,
    ) -> Result<AccessPoint, ClientError> {
        let listed = ap
            .items
            .iter()
            .find(|i| i.name == item)
            .ok_or(ModError::NoItem)?;
        let action = InventoryAction::MoveSomewhere {
            count,
            from: InventoryLocation::Detached(ap.inventory.clone()),
            from_list: ITEM_LIST.to_string(),
            from_index: listed.slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.ask(ap, Ask::Action(action)).await
    }

    /// Puts `count` items from slot `slot` of the player's main list into the
    /// network, through the access point `ap` shows, and reads its list
    /// again. What the network has no room for comes back, and
    /// [`AccessPoint::error`] says so.
    pub async fn deposit(
        &mut self,
        ap: &AccessPoint,
        slot: u32,
        count: u16,
    ) -> Result<AccessPoint, ClientError> {
        let action = InventoryAction::Move {
            count,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: slot,
            to: InventoryLocation::Detached(ap.inventory.clone()),
            to_list: INSERT_LIST.to_string(),
            to_index: 0,
        };
        self.ask(ap, Ask::Action(action)).await
    }

    /// Puts everything in the player's main list that the network has room
    /// for into it, as the access point's "deposit all" button does, and
    /// reads its list again.
    pub async fn deposit_all(&mut self, ap: &AccessPoint) -> Result<AccessPoint, ClientError> {
        self.ask(ap, Ask::Press(DEPOSIT_ALL, &[])).await
    }

    /// Has the access point `ap` shows list only the items whose description
    /// holds `text` (in any case), or, for `group:<name>`, the items in that
    /// group, and reads its list again.
    pub async fn search(
        &mut self,
        ap: &AccessPoint,
        text: &str,
    ) -> Result<AccessPoint, ClientError> {
        self.ask(ap, Ask::Press(SEARCH, &[(SEARCH_FIELD, text)]))
            .await
    }

    /// Clears the search of the access point `ap` shows, and reads its list
    /// again.
    pub async fn clear_search(&mut self, ap: &AccessPoint) -> Result<AccessPoint, ClientError> {
        self.ask(ap, Ask::Press(CLEAR_SEARCH, &[])).await
    }

    /// Has the access point `ap` shows list only items of one kind, and reads
    /// its list again.
    pub async fn filter(
        &mut self,
        ap: &AccessPoint,
        filter: Filter,
    ) -> Result<AccessPoint, ClientError> {
        self.ask(ap, Ask::Press(filter.button(), &[])).await
    }

    /// Has the access point `ap` shows list its items in another order, and
    /// reads its list again.
    pub async fn sort(&mut self, ap: &AccessPoint, sort: Sort) -> Result<AccessPoint, ClientError> {
        self.ask(ap, Ask::Press(sort.button(), &[])).await
    }

    /// Has the access point `ap` shows another page of its list, and reads
    /// that. The access point does not answer a turn to the page it already
    /// shows (before the first or past the last), so that gives `ap` back as
    /// it is.
    pub async fn turn_page(
        &mut self,
        ap: &AccessPoint,
        turn: PageTurn,
    ) -> Result<AccessPoint, ClientError> {
        let stays = match turn {
            PageTurn::First | PageTurn::Previous => ap.page <= 1,
            PageTurn::Next | PageTurn::Last => ap.page >= ap.pages,
        };
        if stays {
            return Ok(ap.clone());
        }
        self.ask(ap, Ask::Press(turn.button(), &[])).await
    }

    /// What the requester at `pos` is set to, from the map the client has.
    /// `None` if the client has no requester there.
    #[must_use]
    pub fn requester(&self, pos: V3s16) -> Option<Requester> {
        requester(pos, self.client.session().world().metadata(pos)?)
    }

    /// The wireless access pads in the player's main list.
    #[must_use]
    pub fn pads(&self) -> Vec<Pad> {
        self.client
            .session()
            .inventory()
            .list("main")
            .map(|l| {
                l.items
                    .iter()
                    .zip(0..)
                    .filter_map(|(stack, slot)| pad(slot, stack))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Syncs the pad in slot `slot` of the player's main list to the access
    /// point at `access_point`, as a player does: holding the pad, sneaking,
    /// it punches the access point, which must be in reach. Waits until the
    /// client sees the pad synced. The pad must be in the hotbar, else
    /// [`InteractError::NoSuchSlot`](crate::session::InteractError::NoSuchSlot).
    /// [`ModError::NoItem`] if the slot holds no pad;
    /// [`ModError::NotAvailable`] if the pad has no range yet, which it gets
    /// in a Wireless Upgrader.
    pub async fn sync_pad(&mut self, slot: u32, access_point: V3s16) -> Result<Pad, ClientError> {
        if self.pad_in(slot)?.range == 0 {
            return Err(ModError::NotAvailable.into());
        }
        let wield = u16::try_from(slot).map_err(|_| ModError::NoItem)?;
        self.client.set_wield_index(wield).await?;
        let held = self.client.session().held_keys();
        self.client.set_held_keys(Keys {
            sneak: true,
            ..held
        });
        let above = V3s16 {
            y: access_point.y + 1,
            ..access_point
        };
        let used = self
            .client
            .use_item(PointedThing::Node {
                under: access_point,
                above,
            })
            .await;
        self.client.set_held_keys(held);
        used?;
        let synced = |s: &crate::session::Session<A>| {
            pad_in_slot(s.inventory(), slot).filter(|p| p.synced_to == Some(access_point))
        };
        self.client
            .wait_until(ReplyTiming::default().limit, |s| synced(s).is_some())
            .await?;
        synced(self.client.session()).ok_or_else(|| ModError::NoAnswer.into())
    }

    /// The pad in slot `slot` of the player's main list.
    /// [`ModError::NoItem`] if there is none.
    fn pad_in(&self, slot: u32) -> Result<Pad, ClientError> {
        pad_in_slot(self.client.session().inventory(), slot).ok_or_else(|| ModError::NoItem.into())
    }

    /// Upgrades the item in slot `from` of the player's main list in the
    /// Wireless Upgrader at `pos`, for two of the player's wireless
    /// crystals, as a player does: it puts the crystals and the item in,
    /// tunes the crystals' waves to the targets the upgrader sets, and
    /// presses Upgrade. A wireless access pad gets 250 more range (by
    /// default); a recursive upgrade gets one round of synchronization of
    /// two. Opens the upgrader (with a right click, so it must be in reach),
    /// closes it again, and gives the item back to slot `from`, or wherever
    /// there is room if `from` held more than the one; returns it.
    ///
    /// [`ModError::NoItem`] if slot `from` holds neither, or the player has
    /// fewer than two crystals; [`ModError::NotAvailable`] if the recursive
    /// upgrade is fully synchronized, or the client has no upgrader at
    /// `pos`; [`ModError::NotEmpty`] if the upgrader holds anything. A pad
    /// at its greatest range is not upgraded, and the server then does not
    /// answer, [`ModError::NoAnswer`].
    pub async fn use_wireless_upgrader(
        &mut self,
        pos: V3s16,
        from: u32,
    ) -> Result<ItemStack, ClientError> {
        let stack = self.main_stack(from)?;
        match synchronization(&stack) {
            Some(Synchronization::Full) => return Err(ModError::NotAvailable.into()),
            None if stack.name != WIRELESS_ACCESS_PAD => return Err(ModError::NoItem.into()),
            _ => {}
        }
        let crystals = self.crystal_slots()?;
        let metadata = self.client.session().world().metadata(pos);
        match metadata.and_then(|m| upgrader_empty(pos, m)) {
            None => return Err(ModError::NotAvailable.into()),
            Some(false) => return Err(ModError::NotEmpty.into()),
            Some(true) => {}
        }

        let form = self.open(pos, UPGRADER_FORM).await?;
        // a recursive upgrade puts the upgrader in hard mode; the server's
        // setting can too, which its form shows with no upgrade in
        let hard = stack.name == RECURSIVE_UPGRADE || has_button(&form, SHIFT_LEFT[0]);
        for (list, slot) in CRYSTAL_LISTS.iter().zip(crystals) {
            self.move_one_in(pos, slot, list, 0).await?;
        }
        // the upgrader sets its targets when the item goes in, with both
        // crystals there
        self.move_one_in(pos, from, UPGRADED_LIST, 0).await?;
        let waves = self.wait_for(pos, Waves::ready, |_| true).await?;
        for button in waves.presses(hard) {
            self.send(UPGRADER_FORM, &[(button, String::new())]).await?;
            self.client
                .shown_form(UPGRADER_FORM, ReplyTiming::default(), |_| true)
                .await?;
        }
        self.send(UPGRADER_FORM, &[(APPLY, String::new())]).await?;
        let (upgraded, _) = self
            .wait_for(pos, upgrader_holds, |(_, crystals)| !crystals)
            .await?;
        let upgraded = upgraded.ok_or(ModError::NotAvailable)?;

        let back_to_from = self.main_stack(from).is_err();
        let action = if back_to_from {
            InventoryAction::Move {
                count: 1,
                from: InventoryLocation::NodeMeta(pos),
                from_list: UPGRADED_LIST.to_string(),
                from_index: 0,
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".to_string(),
                to_index: from,
            }
        } else {
            InventoryAction::MoveSomewhere {
                count: 1,
                from: InventoryLocation::NodeMeta(pos),
                from_list: UPGRADED_LIST.to_string(),
                from_index: 0,
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".to_string(),
            }
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, upgrader_holds, |(item, _)| item.is_none())
            .await?;
        if back_to_from {
            let back = |s: &crate::session::Session<A>| {
                s.inventory()
                    .list("main")
                    .and_then(|l| l.items.get(from as usize))
                    .is_some_and(|s| s.metadata == upgraded.metadata && s.name == upgraded.name)
            };
            self.client
                .wait_until(ReplyTiming::default().limit, back)
                .await?;
        }
        self.send(UPGRADER_FORM, &[(QUIT, "true".to_string())])
            .await?;
        Ok(upgraded)
    }

    /// The slots of the player's main list to take two wireless crystals
    /// from: the same slot twice if it holds two.
    /// [`ModError::NoItem`] if the player has fewer than two.
    fn crystal_slots(&self) -> Result<[u32; 2], ClientError> {
        let main = self.client.session().inventory().list("main");
        let mut slots = main
            .into_iter()
            .flat_map(|l| l.items.iter().zip(0..))
            .filter(|(s, _)| s.name == WIRELESS_CRYSTAL)
            .flat_map(|(s, slot)| std::iter::repeat_n(slot, usize::from(s.count.min(2))));
        match (slots.next(), slots.next()) {
            (Some(first), Some(second)) => Ok([first, second]),
            _ => Err(ModError::NoItem.into()),
        }
    }

    /// The stack in slot `from` of the player's main list.
    /// [`ModError::NoItem`] if it is empty.
    fn main_stack(&self, from: u32) -> Result<ItemStack, ClientError> {
        self.client
            .session()
            .inventory()
            .list("main")
            .and_then(|l| l.items.get(from as usize))
            .filter(|s| !s.name.is_empty())
            .cloned()
            .ok_or_else(|| ModError::NoItem.into())
    }

    /// The crafting upgrade in the access point at `pos`, from the map the
    /// client has: [`AUTOCRAFTING_UPGRADE`] or [`RECURSIVE_UPGRADE`]. `None`
    /// if it has none, or the client has no access point there.
    #[must_use]
    pub fn access_point_upgrade(&self, pos: V3s16) -> Option<String> {
        upgrade_of(pos, self.client.session().world().metadata(pos)?).flatten()
    }

    /// Puts the crafting upgrade in slot `from` of the player's main list
    /// into the access point at `pos`. Opens it (with a right click, so it
    /// must be in reach) and waits until the client sees it there.
    /// [`ModError::NoItem`] if slot `from` holds no crafting upgrade;
    /// [`ModError::NotEmpty`] if the access point has one.
    pub async fn add_access_point_upgrade(
        &mut self,
        pos: V3s16,
        from: u32,
    ) -> Result<Option<String>, ClientError> {
        let item = self.main_item(from)?;
        if item != AUTOCRAFTING_UPGRADE && item != RECURSIVE_UPGRADE {
            return Err(ModError::NoItem.into());
        }
        if self.access_point_upgrade(pos).is_some() {
            return Err(ModError::NotEmpty.into());
        }
        self.open(pos, ACCESS_POINT_FORM).await?;
        self.move_one_in(pos, from, AP_UPGRADE_LIST, 0).await?;
        self.wait_for(pos, upgrade_of, |u| u.as_deref() == Some(item.as_str()))
            .await
    }

    /// Takes the crafting upgrade out of the access point at `pos`, into the
    /// player's main list. Opens it, as
    /// [`add_access_point_upgrade`](Self::add_access_point_upgrade) does.
    /// [`ModError::NoItem`] if it has none. The access point keeps it while
    /// its crafting output holds items: the server then does not answer,
    /// [`ModError::NoAnswer`].
    pub async fn remove_access_point_upgrade(
        &mut self,
        pos: V3s16,
    ) -> Result<Option<String>, ClientError> {
        if self.access_point_upgrade(pos).is_none() {
            return Err(ModError::NoItem.into());
        }
        self.open(pos, ACCESS_POINT_FORM).await?;
        let action = InventoryAction::MoveSomewhere {
            count: 1,
            from: InventoryLocation::NodeMeta(pos),
            from_list: AP_UPGRADE_LIST.to_string(),
            from_index: 0,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, upgrade_of, Option::is_none).await
    }

    /// What the mass storage at `pos` holds and is set to, from the map the
    /// client has. `None` if the client has no mass storage there.
    #[must_use]
    pub fn mass_storage(&self, pos: V3s16) -> Option<MassStorage> {
        mass_storage(pos, self.client.session().world().metadata(pos)?)
    }

    /// Sets slot `slot` (from 0) of the mass storage at `pos` to hold the
    /// item in slot `from` of the player's main list, which the player
    /// keeps. Opens it, as [`set_storage_slot`](Self::set_storage_slot)
    /// does. [`ModError::NoItem`] if slot `from` is empty;
    /// [`ModError::NotEmpty`] if the slot holds items. The mass storage
    /// takes no item that only stacks to one, such as a tool: the server
    /// then does not answer, [`ModError::NoAnswer`].
    pub async fn set_storage_item(
        &mut self,
        pos: V3s16,
        slot: u32,
        from: u32,
    ) -> Result<MassStorage, ClientError> {
        let item = self.main_item(from)?;
        self.empty_storage_slot(pos, slot)?;
        self.open(pos, STORAGE_FORM).await?;
        self.move_one_in(pos, from, RESERVED_LIST, slot).await?;
        self.wait_for(pos, mass_storage, |s| {
            s.slots[slot as usize].item.as_deref() == Some(item.as_str())
        })
        .await
    }

    /// Clears the item slot `slot` (from 0) of the mass storage at `pos` is
    /// set to, so it holds nothing. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does.
    /// [`ModError::NotEmpty`] if the slot holds items.
    pub async fn clear_storage_item(
        &mut self,
        pos: V3s16,
        slot: u32,
    ) -> Result<MassStorage, ClientError> {
        self.empty_storage_slot(pos, slot)?;
        self.open(pos, STORAGE_FORM).await?;
        let action = InventoryAction::MoveSomewhere {
            count: 1,
            from: InventoryLocation::NodeMeta(pos),
            from_list: RESERVED_LIST.to_string(),
            from_index: slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, mass_storage, |s| s.slots[slot as usize].item.is_none())
            .await
    }

    /// Puts `count` of the items in slot `from` of the player's main list
    /// into the mass storage at `pos`, through its input slot, into the
    /// slot set to hold them. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does, and waits until
    /// the client sees what went in, which is less if the slot fills.
    /// [`ModError::NoItem`] if slot `from` is empty; [`ModError::NoRoom`]
    /// if no slot is set to the item or it is full.
    pub async fn store(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<MassStorage, ClientError> {
        let item = self.main_item(from)?;
        let storage = self.known_storage(pos)?;
        let before = stored(&storage, &item);
        let room = storage
            .slots
            .iter()
            .any(|s| s.item.as_deref() == Some(item.as_str()) && s.count < storage.capacity);
        if !room {
            return Err(ModError::NoRoom.into());
        }
        self.open(pos, STORAGE_FORM).await?;
        let action = InventoryAction::Move {
            count,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: STORAGE_INPUT.to_string(),
            to_index: 0,
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, mass_storage, |s| stored(s, &item) > before)
            .await
    }

    /// Puts all the player holds that the mass storage at `pos` has a slot
    /// for into it, with its Deposit button. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does, and waits until
    /// the client sees what went in. [`ModError::NoItem`] if the player
    /// holds nothing it has a slot for.
    pub async fn store_all(&mut self, pos: V3s16) -> Result<MassStorage, ClientError> {
        let storage = self.known_storage(pos)?;
        let items: Vec<String> = storage
            .slots
            .iter()
            .filter_map(|s| s.item.clone())
            .collect();
        let held = self
            .client
            .session()
            .inventory()
            .list("main")
            .is_some_and(|l| l.items.iter().any(|i| items.contains(&i.name)));
        if !held {
            return Err(ModError::NoItem.into());
        }
        let counts = |s: &MassStorage| s.slots.iter().map(|s| s.count).collect::<Vec<_>>();
        let before = counts(&storage);
        self.open(pos, STORAGE_FORM).await?;
        self.send(STORAGE_FORM, &[(STORE_ALL, String::new())])
            .await?;
        self.wait_for(pos, mass_storage, |s| counts(s) != before)
            .await
    }

    /// Takes `count` items out of slot `slot` (from 0) of the mass storage
    /// at `pos`, or all it holds if less, into the player's main list: at
    /// most a stack's worth. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does, and waits until
    /// the client sees them go. [`ModError::NoItem`] if the slot is empty.
    pub async fn take_from_storage(
        &mut self,
        pos: V3s16,
        slot: u32,
        count: u16,
    ) -> Result<MassStorage, ClientError> {
        let storage = self.known_storage(pos)?;
        let before = storage.slots.get(slot as usize).map_or(0, |s| s.count);
        if before == 0 {
            return Err(ModError::NoItem.into());
        }
        self.open(pos, STORAGE_FORM).await?;
        let action = InventoryAction::MoveSomewhere {
            count: count.min(u16::try_from(before).unwrap_or(u16::MAX)),
            from: InventoryLocation::NodeMeta(pos),
            from_list: STORAGE_LIST.to_string(),
            from_index: slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, mass_storage, |s| s.slots[slot as usize].count < before)
            .await
    }

    /// Has the mass storage at `pos` show the item of slot `slot` (from 0)
    /// on its front, or with `None` no item. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does, unless it already
    /// shows that, and closes it, which is when the front changes.
    pub async fn set_front_image(
        &mut self,
        pos: V3s16,
        slot: Option<u32>,
    ) -> Result<MassStorage, ClientError> {
        let storage = self.known_storage(pos)?;
        // the slot already shown, pressed again, shows none
        let Some(press) = (match (storage.front_image, slot) {
            (now, wanted) if now == wanted => None,
            (_, Some(wanted)) => Some(wanted),
            (Some(now), None) => Some(now),
            (None, None) => None,
        }) else {
            return Ok(storage);
        };
        self.open(pos, STORAGE_FORM).await?;
        let button = format!("{PICK_FRONT_IMAGE}{}", press + 1);
        self.send(STORAGE_FORM, &[(&button, String::new())]).await?;
        let storage = self
            .wait_for(pos, mass_storage, |s| s.front_image == slot)
            .await?;
        self.send(STORAGE_FORM, &[(QUIT, "true".to_string())])
            .await?;
        Ok(storage)
    }

    /// Puts the upgrade in slot `from` of the player's main list into
    /// upgrade slot `slot` (from 0) of the mass storage at `pos`. Opens it,
    /// as [`set_storage_slot`](Self::set_storage_slot) does, and waits until
    /// the client sees it there. [`ModError::NoItem`] if slot `from` is
    /// empty; [`ModError::NotEmpty`] if the upgrade slot holds one. The
    /// mass storage takes only its upgrades, and one multiplier: else the
    /// server does not answer, [`ModError::NoAnswer`].
    pub async fn add_upgrade(
        &mut self,
        pos: V3s16,
        slot: u32,
        from: u32,
    ) -> Result<MassStorage, ClientError> {
        let item = self.main_item(from)?;
        if self.upgrade_in(pos, slot)?.is_some() {
            return Err(ModError::NotEmpty.into());
        }
        self.open(pos, STORAGE_FORM).await?;
        self.move_one_in(pos, from, UPGRADE_LIST, slot).await?;
        self.wait_for(pos, mass_storage, |s| {
            s.upgrades[slot as usize].as_deref() == Some(item.as_str())
        })
        .await
    }

    /// Puts the upgrade in slot `from` of the player's main list into
    /// upgrade slot `slot` (from 0) of the mass storage at `pos` in place of
    /// the one there, which goes to the player, through its swap form.
    /// Opens it, as [`set_storage_slot`](Self::set_storage_slot) does.
    /// [`ModError::NoItem`] if slot `from` or the upgrade slot is empty. The
    /// server does not answer, [`ModError::NoAnswer`], if the upgrade would
    /// leave too little room for what a slot holds.
    pub async fn swap_upgrade(
        &mut self,
        pos: V3s16,
        slot: u32,
        from: u32,
    ) -> Result<MassStorage, ClientError> {
        let item = self.main_item(from)?;
        if self.upgrade_in(pos, slot)?.is_none() {
            return Err(ModError::NoItem.into());
        }
        self.open(pos, STORAGE_FORM).await?;
        let button = format!("{SWAP_UPGRADE}{}", slot + 1);
        self.send(STORAGE_FORM, &[(&button, String::new())]).await?;
        self.client
            .shown_form(SWAP_FORM, ReplyTiming::default(), |_| true)
            .await?;
        self.move_one_in(pos, from, SWAP_LIST, 0).await?;
        self.wait_for(pos, mass_storage, |s| {
            s.upgrades[slot as usize].as_deref() == Some(item.as_str())
        })
        .await
    }

    /// Takes the upgrade out of upgrade slot `slot` (from 0) of the mass
    /// storage at `pos`, into the player's main list. Opens it, as
    /// [`set_storage_slot`](Self::set_storage_slot) does.
    /// [`ModError::NoItem`] if the slot is empty. The server does not
    /// answer, [`ModError::NoAnswer`], if that would leave too little room
    /// for what a slot holds.
    pub async fn remove_upgrade(
        &mut self,
        pos: V3s16,
        slot: u32,
    ) -> Result<MassStorage, ClientError> {
        if self.upgrade_in(pos, slot)?.is_none() {
            return Err(ModError::NoItem.into());
        }
        self.open(pos, STORAGE_FORM).await?;
        let action = InventoryAction::MoveSomewhere {
            count: 1,
            from: InventoryLocation::NodeMeta(pos),
            from_list: UPGRADE_LIST.to_string(),
            from_index: slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, mass_storage, |s| s.upgrades[slot as usize].is_none())
            .await
    }

    /// The upgrade in upgrade slot `slot` of the mass storage at `pos`.
    /// [`ModError::NoItem`] if it has no such slot.
    fn upgrade_in(&self, pos: V3s16, slot: u32) -> Result<Option<String>, ClientError> {
        self.known_storage(pos)?
            .upgrades
            .get(slot as usize)
            .cloned()
            .ok_or_else(|| ModError::NoItem.into())
    }

    /// Moves one item from slot `from` of the player's main list to slot
    /// `index` of list `list` of the machine at `pos`.
    async fn move_one_in(
        &mut self,
        pos: V3s16,
        from: u32,
        list: &str,
        index: u32,
    ) -> Result<(), ClientError> {
        let action = InventoryAction::Move {
            count: 1,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: list.to_string(),
            to_index: index,
        };
        self.client.inventory_action(action).await
    }

    /// The mass storage at `pos`, as the client has it.
    /// [`ModError::NotAvailable`] if the client has no mass storage there.
    fn known_storage(&self, pos: V3s16) -> Result<MassStorage, ClientError> {
        self.mass_storage(pos)
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// The name of the item in slot `from` of the player's main list.
    /// [`ModError::NoItem`] if it is empty.
    fn main_item(&self, from: u32) -> Result<String, ClientError> {
        Ok(self.main_stack(from)?.name)
    }

    /// Checks that slot `slot` of the mass storage at `pos` holds nothing,
    /// as its item can only be changed then.
    fn empty_storage_slot(&self, pos: V3s16, slot: u32) -> Result<(), ClientError> {
        let storage = self.known_storage(pos)?;
        match storage.slots.get(slot as usize) {
            Some(s) if s.count == 0 => Ok(()),
            Some(_) => Err(ModError::NotEmpty.into()),
            None => Err(ModError::NoItem.into()),
        }
    }

    /// Sets slot `slot` (from 0) of the mass storage at `pos` to `settings`,
    /// through its slot's form. Opens it (with a right click, so it must be
    /// in reach) and waits until the client sees the change.
    /// [`ModError::NotAvailable`] if the client has no mass storage there.
    pub async fn set_storage_slot(
        &mut self,
        pos: V3s16,
        slot: u32,
        settings: SlotSettings,
    ) -> Result<MassStorage, ClientError> {
        let capacity = self
            .mass_storage(pos)
            .ok_or(ModError::NotAvailable)?
            .capacity;
        let reserve = settings.reserve.min(capacity);
        let demand = settings.demand.min(capacity);
        self.open(pos, STORAGE_FORM).await?;
        let button = format!("{CONFIGURE_SLOT}{}", slot + 1);
        self.send(STORAGE_FORM, &[(&button, String::new())]).await?;
        self.client
            .shown_form(SLOT_FORM, ReplyTiming::default(), |_| true)
            .await?;
        let fields = [
            (SAVE_SLOT, String::new()),
            (RESERVE_FIELD, reserve.to_string()),
            (DEMAND_FIELD, demand.to_string()),
            (DEMAND_CRAFTING_FIELD, settings.demand_crafting.to_string()),
        ];
        self.send(SLOT_FORM, &fields).await?;
        self.wait_for(pos, mass_storage, |s| {
            let s = &s.slots[slot as usize];
            (s.reserve, s.demand, s.demand_crafting) == (reserve, demand, settings.demand_crafting)
        })
        .await
    }

    /// Waits until the machine at `pos`, as `read` reads its metadata, is as
    /// `done` says, as the client sees it, at most [`ReplyTiming::limit`].
    async fn wait_for<T>(
        &mut self,
        pos: V3s16,
        read: fn(V3s16, &NodeMetadata) -> Option<T>,
        done: impl Fn(&T) -> bool,
    ) -> Result<T, ClientError> {
        let read = |s: &crate::session::Session<A>| read(pos, s.world().metadata(pos)?);
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read(s).is_some_and(|m| done(&m))
            })
            .await?;
        read(self.client.session()).ok_or_else(|| ModError::NotAvailable.into())
    }

    /// Sets slot `slot` (from 0) of the requester at `pos` to keep `amount`
    /// in its target: of the item in slot `from` of the player's main list,
    /// which the player keeps, or with `from` `None` of the item the slot
    /// already asks for. Opens the requester (with a right click, so it must
    /// be in reach) and waits until the client sees the change.
    /// [`ModError::NoItem`] if slot `from` is empty; the requester keeps at
    /// most 9999.
    pub async fn set_request(
        &mut self,
        pos: V3s16,
        slot: u32,
        from: Option<u32>,
        amount: u16,
    ) -> Result<Requester, ClientError> {
        let item = from.map(|from| self.main_item(from)).transpose()?;
        self.open(pos, REQUESTER_FORM).await?;
        if let Some(from) = from {
            self.move_one_in(pos, from, REQUEST_LIST, slot).await?;
        }
        let amount = amount.min(9999);
        let field = format!("{REQUEST_AMOUNT}{}", slot + 1);
        let fields = [(SAVE_REQUESTS, String::new()), (&field, amount.to_string())];
        self.send(REQUESTER_FORM, &fields).await?;
        self.wait_for(pos, requester, |r| {
            let s = &r.slots[slot as usize];
            s.amount == u32::from(amount) && (item.is_none() || s.item == item)
        })
        .await
    }

    /// Empties slot `slot` (from 0) of the requester at `pos`, so it asks
    /// for nothing there. Opens it, as [`set_request`](Self::set_request)
    /// does.
    pub async fn clear_request(&mut self, pos: V3s16, slot: u32) -> Result<Requester, ClientError> {
        self.open(pos, REQUESTER_FORM).await?;
        let action = InventoryAction::MoveSomewhere {
            count: 1,
            from: InventoryLocation::NodeMeta(pos),
            from_list: REQUEST_LIST.to_string(),
            from_index: slot,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        let field = format!("{REQUEST_AMOUNT}{}", slot + 1);
        self.send(
            REQUESTER_FORM,
            &[(SAVE_REQUESTS, String::new()), (&field, "0".to_string())],
        )
        .await?;
        self.wait_for(pos, requester, |r| {
            r.slots[slot as usize]
                == Request {
                    item: None,
                    amount: 0,
                }
        })
        .await
    }

    /// Switches the requester at `pos` on or off, opening it unless it
    /// already is.
    pub async fn set_requester_on(
        &mut self,
        pos: V3s16,
        on: bool,
    ) -> Result<Requester, ClientError> {
        if let Some(r) = self.requester(pos).filter(|r| r.on == on) {
            return Ok(r);
        }
        self.open(pos, REQUESTER_FORM).await?;
        self.send(REQUESTER_FORM, &[(ON_OFF, String::new())])
            .await?;
        self.wait_for(pos, requester, |r| r.on == on).await
    }

    /// Has the requester at `pos` fill the list `list` of the inventory
    /// behind it, one its form offers (a furnace offers `src` and `fuel`).
    /// Opens it.
    pub async fn set_requester_target_list(
        &mut self,
        pos: V3s16,
        list: &str,
    ) -> Result<Requester, ClientError> {
        self.open(pos, REQUESTER_FORM).await?;
        self.send(REQUESTER_FORM, &[(TARGET_PICKER, list.to_string())])
            .await?;
        self.wait_for(pos, requester, |r| r.target_list == list)
            .await
    }

    /// Right-clicks the machine at `pos`, which the server must have done
    /// before it takes an answer to the machine's form, and waits for its
    /// form, `form`, which it gives.
    async fn open(&mut self, pos: V3s16, form: &str) -> Result<String, ClientError> {
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        self.client.place(pos, above).await?;
        self.client
            .shown_form(form, ReplyTiming::default(), |_| true)
            .await
    }

    /// Answers the form `form` with `fields`.
    async fn send(&mut self, form: &str, fields: &[(&str, String)]) -> Result<(), ClientError> {
        let fields = fields
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect();
        self.client
            .send_form_fields(form, &Submission { fields })
            .await
    }

    /// Sends `ask` to the access point `ap` shows, which answers with its
    /// form again, and reads that.
    async fn ask(&mut self, ap: &AccessPoint, ask: Ask<'_>) -> Result<AccessPoint, ClientError> {
        let timing = ReplyTiming::default();
        let before = self.listed();
        match ask {
            Ask::Action(action) => self.client.inventory_action(action).await?,
            Ask::Press(button, more) => {
                let fields = std::iter::once((button, ""))
                    .chain(more.iter().copied())
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                self.client
                    .send_form_fields(ACCESS_POINT_FORM, &Submission { fields })
                    .await?;
            }
        }
        let form = self
            .client
            .shown_form(ACCESS_POINT_FORM, timing, |_| true)
            .await?;
        self.read_access_point(ap.pos, &form, &before, timing).await
    }

    /// The item lists of the access points the player has had open, by the
    /// name of their detached inventory.
    fn listed(&self) -> HashMap<String, Vec<ItemStack>> {
        let session = self.client.session();
        session
            .detached_inventory_names()
            .filter_map(|name| {
                let list = session.detached_inventory(name)?.list(ITEM_LIST)?;
                Some((name.to_string(), list.items.clone()))
            })
            .collect()
    }

    /// Reads `form` once its item list has come. The server sends a form at
    /// once, but a detached inventory's changes only at the end of its step,
    /// so the list comes after the form: wait for it to change from what it
    /// was `before`, or at least [`ReplyTiming::quiet`] for a list it already
    /// had, which may not change.
    async fn read_access_point(
        &mut self,
        pos: V3s16,
        form: &str,
        before: &HashMap<String, Vec<ItemStack>>,
        timing: ReplyTiming,
    ) -> Result<AccessPoint, ClientError> {
        let name = item_inventory(form).ok_or(ModError::NotAvailable)?;
        let old = before.get(&name);
        let limit = if old.is_some() {
            timing.quiet
        } else {
            timing.limit
        };
        let arrived = |s: &crate::session::Session<A>| {
            let now = s.detached_inventory(&name).and_then(|i| i.list(ITEM_LIST));
            now.is_some_and(|l| old.is_none_or(|o| *o != l.items))
        };
        match self.client.wait_until(limit, arrived).await {
            Ok(()) => {}
            // a list that was there may simply not have changed
            Err(ClientError::Mod(ModError::NoAnswer)) if old.is_some() => {}
            Err(error) => return Err(error),
        }
        let session = self.client.session();
        access_point(pos, form, |name| session.detached_inventory(name))
            .ok_or_else(|| ModError::NotAvailable.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(name: &str, count: u16, count_meta: Option<&str>) -> ItemStack {
        let mut stack = ItemStack::new(name, count);
        if let Some(text) = count_meta {
            stack
                .metadata
                .insert(COUNT_META.to_string(), text.as_bytes().to_vec());
        }
        stack
    }

    #[test]
    fn a_requesters_metadata_gives_its_slots_and_state() {
        let mut metadata = NodeMetadata::default();
        let mut items = vec![ItemStack::empty(); 8];
        items[2] = ItemStack::new("default:dirt", 1);
        metadata
            .inventory
            .set_list(ferris_luanti_proto::inventory::InventoryList {
                name: REQUEST_LIST.to_string(),
                width: 0,
                items,
            });
        for (field, value) in [("reqamt3", "5"), ("logonoff", "1"), ("demtarlist", "fuel")] {
            metadata
                .fields
                .insert(field.to_string(), value.as_bytes().to_vec());
        }
        let pos = V3s16 { x: 1, y: 2, z: 3 };
        let read = requester(pos, &metadata).unwrap();
        assert!(read.on);
        assert_eq!(read.target_list, "fuel");
        assert_eq!(read.slots.len(), 8);
        assert_eq!(
            read.slots[2],
            Request {
                item: Some("default:dirt".to_string()),
                amount: 5
            }
        );
        assert_eq!(
            read.slots[0],
            Request {
                item: None,
                amount: 0
            }
        );
        assert!(requester(pos, &NodeMetadata::default()).is_none());
    }

    fn list(name: &str, items: Vec<ItemStack>) -> ferris_luanti_proto::inventory::InventoryList {
        ferris_luanti_proto::inventory::InventoryList {
            name: name.to_string(),
            width: 0,
            items,
        }
    }

    #[test]
    fn a_mass_storages_metadata_gives_its_slots_upgrades_and_capacity() {
        let mut metadata = NodeMetadata::default();
        let mut filter = vec![ItemStack::empty(); 8];
        filter[0] = ItemStack::new("default:cobble", 1);
        filter[2] = ItemStack::new("default:dirt", 1);
        let mut storage = vec![ItemStack::empty(); 8];
        storage[0] = ItemStack::new("default:cobble", 3000);
        let mut upgrades = vec![ItemStack::empty(); 4];
        upgrades[1] = ItemStack::new("logistica:storage_upgrade_2", 1);
        upgrades[3] = ItemStack::new("logistica:storage_upgrade_multiplier", 1);
        metadata.inventory.set_list(list("filter", filter));
        metadata.inventory.set_list(list("storage", storage));
        metadata.inventory.set_list(list("upgrade", upgrades));
        for (field, value) in [
            ("logresval1", "10"),
            ("logdemandval3", "64"),
            ("logdemandcraft3", "1"),
            ("logimgpick", "3"),
            ("logstorupgr", "1024"),
            ("logstorupgrmult", "16"),
        ] {
            metadata
                .fields
                .insert(field.to_string(), value.as_bytes().to_vec());
        }
        let pos = V3s16 { x: 1, y: 2, z: 3 };
        let read = mass_storage(pos, &metadata).unwrap();
        // (1024 + 1024) * 16, past what a stack can count
        assert_eq!(read.capacity, 32768);
        assert_eq!(read.front_image, Some(2));
        assert_eq!(read.slots.len(), 8);
        assert_eq!(
            read.slots[0],
            StorageSlot {
                item: Some("default:cobble".to_string()),
                count: 3000,
                reserve: 10,
                demand: 0,
                demand_crafting: false,
            }
        );
        assert_eq!(
            read.slots[2],
            StorageSlot {
                item: Some("default:dirt".to_string()),
                count: 0,
                reserve: 0,
                demand: 64,
                demand_crafting: true,
            }
        );
        assert_eq!(read.slots[1].item, None);
        assert_eq!(
            read.upgrades,
            [
                None,
                Some("logistica:storage_upgrade_2".to_string()),
                None,
                Some("logistica:storage_upgrade_multiplier".to_string())
            ]
        );
        assert!(mass_storage(pos, &NodeMetadata::default()).is_none());

        // with no upgrades, the bare 1024
        let mut bare = NodeMetadata::default();
        bare.inventory
            .set_list(list("storage", vec![ItemStack::empty(); 8]));
        let read = mass_storage(pos, &bare).unwrap();
        assert_eq!((read.capacity, read.front_image), (1024, None));
    }

    #[test]
    fn an_access_points_crafting_tab_gives_its_results_and_recipe() {
        let form = "formspec_version[4]size[15.2,16.05]\
            tabheader[0,0;ap_tab; Main ,Mass Storage,Supply Chests,Easy Crafting;4;false;true]\
            list[nodemeta:1,2,3;ac_upg;13.5,0.9;1,1;0]\
            item_image[0.2,1;0.9,0.9;default:torch]\
            tooltip[0.2,1;0.9,0.9;Torch]\
            button[1.2,1;4.3,0.9;ac_res_1;Torch]\
            item_image[0.2,2.1;0.9,0.9;default:stick]\
            button[1.2,2.1;4.3,0.9;ac_res_2;Stick]\
            image_button[0.2,6.5;0.65,0.65;logistica_icon_prev.png;ac_res_p;;false;false;]\
            label[1.2,6.90;Page 2 / 3]\
            field[0.2,7.45;4.3,0.65;ac_srch;;default t]\
            label[6.6,0.95;Torch]\
            box[6.54,1.44;1.12,1.12;#EE333388]\
            item_image_button[6.60,1.50;1.00,1.00;default:coal_lump;ac_rcp_1;]\
            box[7.64,1.44;1.12,1.12;#2255EE88]\
            item_image[7.70,1.50;1.00,1.00;default:wood]\
            label[8.08,2.08;G]\
            tooltip[7.70,1.50;1.00,1.00;group:wood]\
            label[7.45,5.43;Recipe 1 / 2]\
            label[6.8,6.6;Can craft: 0]\
            label[6.6,5.9;Not enough materials]\
            checkbox[6.6,6.85;ac_plrinv;Also use player inventory;true]\
            button[6.6,7.45;1.8,0.65;ac_craft1;Craft]\
            image_button[7.0,8.45;0.65,0.65;logistica_icon_prev.png;ac_bk;;false;false;]\
            label[10.1,6.3;Output:]\
            list[detached:Logistica_AP_Out_42;ac_output;10.1,6.5;4,3;0]";
        let pos = V3s16 { x: 1, y: 2, z: 3 };
        let mut output = Inventory::new();
        let mut items = vec![ItemStack::empty(); 12];
        items[1] = ItemStack::new("default:stick", 8);
        output.set_list(list("ac_output", items));
        let detached = |name: &str| (name == "Logistica_AP_Out_42").then_some(&output);
        let tab = crafting_tab(pos, form, detached).unwrap();
        assert_eq!(
            tab.output,
            [OutputStack {
                slot: 1,
                item: "default:stick".to_string(),
                count: 8
            }]
        );
        assert_eq!(tab.crafted(), None);
        assert!(tab.enabled);
        assert_eq!(tab.search, "default t");
        assert_eq!((tab.page, tab.pages), (2, 3));
        assert_eq!(
            tab.results,
            [
                CraftResult {
                    item: "default:torch".to_string(),
                    description: "Torch".to_string()
                },
                CraftResult {
                    item: "default:stick".to_string(),
                    description: "Stick".to_string()
                },
            ]
        );
        let recipe = tab.recipe.unwrap();
        assert_eq!(recipe.description, "Torch");
        assert_eq!((recipe.recipe, recipe.recipes), (1, 2));
        assert_eq!(recipe.can_craft, Some(0));
        assert_eq!(recipe.grid.len(), 9);
        assert_eq!(
            recipe.grid[0],
            Some(Ingredient {
                item: "default:coal_lump".to_string(),
                group: None,
                have: false
            })
        );
        assert_eq!(
            recipe.grid[1],
            Some(Ingredient {
                item: "default:wood".to_string(),
                group: Some("wood".to_string()),
                have: true
            })
        );
        assert!(recipe.grid[2..].iter().all(Option::is_none));
        assert_eq!(tab.status.as_deref(), Some("Not enough materials"));
        assert!(tab.use_player_inventory);
        assert!((tab.can_go_back, tab.can_go_forward) == (true, false));

        // with no upgrade, and on another tab
        let bare = "tabheader[0,0;ap_tab;a,b,c,d;4;false;true]\
            field[0.2,7.45;4.3,0.65;ac_srch;;]\
            label[0.2,6.6;Enter 2+ characters to search]\
            label[7.3,4.0;Insert Autocrafting Upgrade to enable]";
        let tab = crafting_tab(pos, bare, |_| None).unwrap();
        assert!(!tab.enabled);
        assert_eq!((tab.page, tab.pages, tab.results.len()), (0, 0, 0));
        assert!(tab.recipe.is_none());
        assert!(tab.output.is_empty());
        let other_tab = "tabheader[0,0;ap_tab;a,b,c,d;1;false;true]";
        assert!(crafting_tab(pos, other_tab, |_| None).is_none());
        let crafted = format!("{bare}label[6.6,5.9;Crafted: 3]");
        let tab = crafting_tab(pos, &crafted, |_| None).unwrap();
        assert_eq!(tab.crafted(), Some(3));
        assert!(!tab.recursive);
        assert!(tab.plan.is_empty());

        // with the recursive upgrade, after a check
        let recursive = "tabheader[0,0;ap_tab;a,b,c,d;4;false;true]\
            label[10.1,2.2;Recursive Crafting]\
            button[10.1,2.7;2.3,0.65;ac_rec_chk;Check]\
            button[12.5,2.7;2.3,0.65;ac_rec_cft;Craft]\
            textlist[10.1,3.45;4.9,1.3;ac_rec_tl;Will craft: Wooden Ladder x5,2x Apple Wood Planks;0;false]";
        let tab = crafting_tab(pos, recursive, |_| None).unwrap();
        assert!(tab.recursive);
        assert_eq!(
            tab.plan,
            ["Will craft: Wooden Ladder x5", "2x Apple Wood Planks"]
        );
        let without = "tabheader[0,0;ap_tab;a,b,c,d;4;false;true]\
            label[10.1,3.0;Insert Recursive Crafting Upgrade to enable]";
        assert!(!crafting_tab(pos, without, |_| None).unwrap().recursive);

        // through a pad, without a synchronized recursive upgrade
        let pad = "tabheader[0,0;ap_tab;a,b,c,d;4;false;true]\
            label[4.5,4.0;Easy Crafting via\nWireless Access Pad\nonly available with\na Synchronized Recursive Upgrade]";
        let tab = crafting_tab(pos, pad, |_| None).unwrap();
        assert!(!tab.enabled && !tab.recursive);
    }

    #[test]
    fn a_pads_item_metadata_gives_its_range_and_access_point() {
        let mut stack = ItemStack::new(WIRELESS_ACCESS_PAD, 1);
        assert_eq!(
            pad(3, &stack),
            Some(Pad {
                slot: 3,
                range: 0,
                synced_to: None
            })
        );
        for (field, value) in [("log_range", "500"), ("logacptps", "l_-12,9,340")] {
            stack
                .metadata
                .insert(field.to_string(), value.as_bytes().to_vec());
        }
        assert_eq!(
            pad(0, &stack),
            Some(Pad {
                slot: 0,
                range: 500,
                synced_to: Some(V3s16 {
                    x: -12,
                    y: 9,
                    z: 340
                })
            })
        );
        assert!(pad(0, &ItemStack::new("default:stick", 1)).is_none());
    }

    #[test]
    fn the_upgraders_waves_are_tuned_with_the_fewest_presses() {
        let count =
            |presses: &[&str], button: &str| presses.iter().filter(|b| **b == button).count();
        // frequencies only: 300 -> 400 and 1000 -> 900
        let easy = Waves {
            current: [(300, -3000), (1000, 2500)],
            target: [(400, 0), (900, 500)],
        };
        let presses = easy.presses(false);
        assert_eq!(count(&presses, "FUP1"), 2);
        assert_eq!(count(&presses, "FDN2"), 2);
        assert_eq!(presses.len(), 4, "{presses:?}");
        // the other pairing is nearer: crystal 1 to the second target
        let swapped = Waves {
            current: [(900, 0), (400, 0)],
            target: [(400, 0), (950, 0)],
        };
        assert_eq!(swapped.presses(false), ["FUP1"]);
        // in hard mode the phases count too, only ever shifted left (up),
        // through 2500 to -3000
        let hard = Waves {
            current: [(400, 2000), (400, -3000)],
            target: [(400, -2500), (400, -3000)],
        };
        let presses = hard.presses(true);
        assert_eq!(count(&presses, "SL1"), 3, "{presses:?}");
        assert_eq!(presses.len(), 3);
        assert!(
            Waves {
                current: [(200, 0), (2000, 500)],
                target: [(2000, 500), (200, 0)],
            }
            .presses(true)
            .is_empty()
        );
    }

    #[test]
    fn a_recursive_upgrades_synchronization_is_read_from_its_metadata() {
        let mut stack = ItemStack::new(RECURSIVE_UPGRADE, 1);
        assert_eq!(synchronization(&stack), Some(Synchronization::None));
        stack.metadata.insert("synced1".to_string(), b"10".to_vec());
        assert_eq!(synchronization(&stack), Some(Synchronization::Partial));
        stack.metadata.insert("synced2".to_string(), b"20".to_vec());
        assert_eq!(synchronization(&stack), Some(Synchronization::Full));
        assert_eq!(synchronization(&ItemStack::new("default:stick", 1)), None);
    }

    #[test]
    fn a_listed_count_is_the_stacks_unless_the_access_point_wrote_one() {
        assert_eq!(listed_count(&stack("default:dirt", 30, None)), (30, false));
        assert_eq!(
            listed_count(&stack("default:pick_steel", 1, Some("3"))),
            (3, false)
        );
        assert_eq!(
            listed_count(&stack("default:dirt", 65535, Some("1.5k"))),
            (1500, true)
        );
        assert_eq!(
            listed_count(&stack("default:dirt", 65535, Some("12M"))),
            (12_000_000, true)
        );
    }

    #[test]
    fn an_access_points_form_gives_its_page_and_the_listed_items() {
        let form = "formspec_version[4]size[15,12]\
            list[detached:Logistica_AP_ab12bob;fake;0.2,1.2;8,4;0]\
            label[12.0,7.3;Page: 2 / 3]\
            image[5.1,6.3;1,1;logistica_blank.png]\
            image[6.0,6.3;1,1;logistica_blank.png]\
            image[6.9,6.3;1,1;logistica_blank.png]\
            image[7.8,6.3;1,1;logistica_icon_highlight.png]\
            image[8.7,6.3;1,1;logistica_blank.png]\
            image[11.0,6.3;1,1;logistica_blank.png]\
            image[11.9,6.3;1,1;logistica_blank.png]\
            image[12.8,6.3;1,1;logistica_icon_highlight.png]\
            image[13.7,6.3;1,1;logistica_blank.png]\
            field[5.2,7.5;2.8,0.8;srch_fld;;pick]";
        let mut inventory = Inventory::new();
        inventory.set_list(ferris_luanti_proto::inventory::InventoryList {
            name: ITEM_LIST.to_string(),
            width: 0,
            items: vec![
                stack("default:cobble", 50, None),
                ItemStack::empty(),
                stack("default:pick_steel", 1, Some("2")),
            ],
        });
        let pos = V3s16 { x: 1, y: 2, z: 3 };
        let read = access_point(pos, form, |name| {
            (name == "Logistica_AP_ab12bob").then_some(&inventory)
        })
        .unwrap();
        assert_eq!((read.page, read.pages), (2, 3));
        assert_eq!(
            (read.filter, read.sort, read.search.as_str()),
            (Filter::Tools, Sort::Count, "pick")
        );
        assert_eq!(
            read.items,
            vec![
                NetworkItem {
                    slot: 0,
                    name: "default:cobble".to_string(),
                    count: 50,
                    rounded: false
                },
                NetworkItem {
                    slot: 2,
                    name: "default:pick_steel".to_string(),
                    count: 2,
                    rounded: false
                },
            ]
        );
        assert!(access_point(pos, "size[8,9]", |_| None).is_none());
    }
}
