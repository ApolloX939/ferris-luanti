//! Typed access to what mods show in their forms.

use ferris_luanti_proto::formspec::{Element, Pos};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use crate::session::{AuthProvider, Session};
use ferris_luanti_proto::text::{translate_without_catalog, unescape_enriched};

pub mod armor;
pub mod i3;
pub mod logistica;
pub mod sbz_ui;
pub mod techage;
pub mod technic;
pub mod unified_inventory;

/// The text of the metadata field `name`, if it has one.
pub(crate) fn field<'m>(metadata: &'m NodeMetadata, name: &str) -> Option<&'m str> {
    std::str::from_utf8(metadata.field(name)?).ok()
}

/// The number in the metadata field `name`, 0 if it has none.
pub(crate) fn number(metadata: &NodeMetadata, name: &str) -> u32 {
    field(metadata, name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// The stacks of `list`, slot by slot.
pub(crate) fn stacks(metadata: &NodeMetadata, list: &str) -> Vec<Option<(String, u16)>> {
    metadata.inventory.list(list).map_or_else(Vec::new, |l| {
        l.items
            .iter()
            .map(|s| (!s.name.is_empty()).then(|| (s.name.clone(), s.count)))
            .collect()
    })
}

/// The name a node's own form (in its metadata) is answered with.
pub(crate) const NODE_FORM: &str = "";

/// Reads the node at `pos` with `reader`, from the map `session` has.
pub(crate) fn read_in<A: AuthProvider, T>(
    session: &Session<A>,
    pos: V3s16,
    reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
) -> Option<T> {
    let name = session.node_name(session.world().node(pos)?.content)?;
    reader(pos, name, session.world().metadata(pos)?)
}

/// Text from a form as it reads: translated, without colors.
pub(crate) fn plain(text: &str) -> String {
    unescape_enriched(&translate_without_catalog(text))
}

/// Every element, those inside containers too.
pub(crate) fn flatten<'a>(elements: &'a [Element], into: &mut Vec<&'a Element>) {
    for element in elements {
        match element {
            Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                flatten(elements, into);
            }
            other => into.push(other),
        }
    }
}

/// Every element with where it is in the form: what a container holds is
/// placed from the container's own position, which adds up for containers in
/// containers. An element with no position of its own is at the position of
/// what holds it.
pub(crate) fn positioned<'a>(
    elements: &'a [Element],
    origin: Pos,
    into: &mut Vec<(Pos, &'a Element)>,
) {
    let shifted = |by: Pos| Pos {
        x: origin.x + by.x,
        y: origin.y + by.y,
    };
    for element in elements {
        match element {
            Element::Container { pos, elements } => positioned(elements, shifted(*pos), into),
            Element::ScrollContainer { pos, elements, .. } => {
                positioned(elements, shifted(*pos), into);
            }
            Element::ItemImageButton { pos, .. }
            | Element::ImageButton { pos, .. }
            | Element::Image { pos, .. }
            | Element::Label { pos, .. }
            | Element::Button { pos, .. } => into.push((shifted(*pos), element)),
            other => into.push((origin, other)),
        }
    }
}

/// A cell of a guide's grid while it is read: its row and column on the
/// form, and what goes in it.
pub(crate) type Placed = (i32, i32, Option<(Ingredient, u16)>);

/// An item and count from an item string such as `default:stick 4`.
pub(crate) fn stack(item: &str) -> (String, u16) {
    let mut words = item.split(' ');
    let name = words.next().unwrap_or("").to_string();
    let count = words.next().and_then(|n| n.parse().ok()).unwrap_or(1);
    (name, count)
}

/// What an item browser shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemList {
    /// The search in effect; empty for none.
    pub filter: String,
    /// The items on this page.
    pub items: Vec<String>,
    /// The page, counting from 1.
    pub page: usize,
    /// How many pages there are.
    pub pages: usize,
}

/// What goes in one cell of a recipe's grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ingredient {
    /// This item.
    Item(String),
    /// Any item of the group (or of all the groups, comma separated).
    Group(String),
}

/// A way to make something, as a crafting guide shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// How it is made, in the guide's words, such as `Crafting` or
    /// `Cooking (3 seconds)`.
    pub method: String,
    /// What it makes, and how many.
    pub output: (String, u16),
    /// How many cells make a row of the grid.
    pub width: usize,
    /// The grid, row by row: what goes in each cell, and how many of it
    /// (usually 1; some games' machines take more); `None` is an empty cell.
    pub ingredients: Vec<Option<(Ingredient, u16)>>,
}

/// Why a mod's form could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModError {
    /// The server's inventory form is not the mod's: the mod is not there, or
    /// the form has not arrived yet.
    NotAvailable,
    /// The server did not answer with the expected form in time.
    NoAnswer,
    /// There is no recipe to use.
    NoRecipe,
    /// The item is not where it has to be: not in the inventory to be worn,
    /// or not worn to be taken off.
    NoItem,
    /// There is no free slot to move the item to.
    NoRoom,
    /// The slot still holds items, so it cannot be changed.
    NotEmpty,
    /// The tool has too little charge left for what it is to do.
    NoCharge,
}

impl std::fmt::Display for ModError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAvailable => "the server's inventory form is not the mod's",
            Self::NoAnswer => "the mod did not answer in time",
            Self::NoRecipe => "there is no recipe",
            Self::NoItem => "the item is not there",
            Self::NoRoom => "there is no free slot",
            Self::NotEmpty => "the slot still holds items",
            Self::NoCharge => "the tool has too little charge",
        })
    }
}

impl std::error::Error for ModError {}
