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
//! Each method right-clicks a machine or answers its form and waits for the
//! server's new form, at most [`ReplyTiming::limit`]. Events read meanwhile
//! still come from [`Client::next_event`].

use std::collections::HashMap;

use ferris_luanti_proto::formspec::{Element, Formspec, ListLocation, Submission};
use ferris_luanti_proto::inventory::{Inventory, InventoryAction, InventoryLocation, ItemStack};
use ferris_luanti_proto::wire::V3s16;

use super::{ModError, flatten, plain};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::AuthProvider;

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
        self.read_access_point(pos, &form, &before, timing).await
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
