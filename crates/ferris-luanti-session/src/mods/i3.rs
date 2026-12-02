//! The forms of the `i3` mod.
//!
//! The mod replaces the player's inventory form (`Session::inventory_formspec`)
//! with one that has an item browser, and answers a press on an item with the
//! page about it: its recipes (how to make it) above, and its usages (what it
//! is an ingredient of) below, each shown one at a time. The server must be
//! told the client reads formspec version 6 or newer
//! ([`Config::formspec_version`](crate::session::Config::formspec_version),
//! which is what a client reports unless set lower), or the mod shows a form
//! that kicks the player.

use std::collections::{HashSet, VecDeque};

use ferris_luanti_proto::formspec::{Element, Formspec, Pos, TooltipTarget};

use super::{Ingredient, ItemList, ModError, Placed, Recipe, flatten, plain, stack};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Event};

/// The escape that starts the color of the label with an item's own name.
const NAME_COLOR: &str = "(c@#7bf)";

/// How far below a panel's arrow the numbers of its recipes are.
const NUMBERS_BELOW_ARROW: f32 = 1.84;

/// How far from its arrow a panel's cells and labels are, at most. The
/// panels are twice that apart.
const PANEL_REACH: f32 = 2.0;

/// One of the two panels of an item's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    /// The recipe or usage shown, counting from 1; 0 if there are none.
    pub number: usize,
    /// How many there are.
    pub of: usize,
    /// What is shown. `None` if there is nothing, or what is shown is not a
    /// recipe: the mod lists what an item burns for as a usage with no
    /// output.
    pub recipe: Option<Recipe>,
}

/// An item's page: what makes it, and what it makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPage {
    /// The item it is about. See [`is_about`](Self::is_about) for how to
    /// compare it.
    pub item: String,
    /// How to make it.
    pub recipes: Panel,
    /// What it is used for.
    pub usages: Panel,
}

impl ItemPage {
    /// Whether the page is about `item`. The name in [`item`](Self::item) is
    /// cut short, ending in `...`, when it is a long one of an item with no
    /// picture; it is then the start of the item's name.
    pub fn is_about(&self, item: &str) -> bool {
        self.item == item
            || self
                .item
                .strip_suffix("...")
                .is_some_and(|start| item.starts_with(start))
    }
}

/// Reads the item browser. `None` if the form has none, such as one that
/// shows an item's page.
pub fn item_list(formspec: &str) -> Option<ItemList> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    let mut found = None;
    let mut filter = String::new();
    let mut items = Vec::new();
    for element in elements {
        match element {
            Element::Button { name, label, .. } if name == "pagenum" => {
                // "1 / 3"
                let (page, pages) = plain(label)
                    .split_once(" / ")
                    .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))?;
                found = Some((page, pages));
            }
            Element::Field { name, default, .. } if name == "filter" => filter = plain(default),
            Element::ItemImageButton { item, name, .. } if !item.is_empty() && item == name => {
                items.push(item.clone());
            }
            _ => {}
        }
    }
    let (page, pages) = found?;
    Some(ItemList {
        filter,
        items,
        page,
        pages,
    })
}

/// Text with the markup of a hypertext taken out, one line for each piece.
fn lines(markup: &str) -> Vec<String> {
    let mut text = String::new();
    let mut in_tag = false;
    for c in markup.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push('\n');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.lines()
        .map(plain)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The ingredient a cell's button name stands for: `group!wood!default:wood`
/// is any of the group `wood`, shown as a node of it.
fn ingredient(name: &str) -> Option<Ingredient> {
    if name.is_empty() {
        return None;
    }
    Some(match name.strip_prefix("group!") {
        Some(rest) => Ingredient::Group(rest.split('!').next().unwrap_or(rest).to_string()),
        None => Ingredient::Item(name.to_string()),
    })
}

/// The count written on a cell that has no item to carry it: a label with a
/// number at the cell's lower right, 0.8 across and 0.9 down. 1 without one.
fn count_label(cell: Pos, elements: &[&Element]) -> u16 {
    let here = |p: &Pos| (p.x - cell.x - 0.8).abs() < 0.05 && (p.y - cell.y - 0.9).abs() < 0.05;
    elements
        .iter()
        .find_map(|e| match e {
            Element::Label { pos, text, .. } if here(pos) => plain(text).trim().parse().ok(),
            _ => None,
        })
        .unwrap_or(1)
}

/// The recipe a panel shows, around its arrow: the cells to the left, the
/// output to the right. `None` if there is no output (what an item burns for
/// shows only the item).
fn recipe_at(arrow: Pos, elements: &[&Element]) -> Option<Recipe> {
    let near = |pos: &Pos| (pos.y - arrow.y).abs() <= PANEL_REACH;
    let at = |v: f32| (v * 100.0).round() as i32;
    let mut cells: Vec<Placed> = Vec::new();
    let mut output = None;
    let mut method = None;
    for element in elements {
        match element {
            Element::ItemImageButton {
                pos, item, name, ..
            } if near(pos) => {
                if pos.x < arrow.x {
                    // the count is after the item, but a group cell drawn
                    // as an animation shows no item
                    let count = if item.is_empty() {
                        count_label(*pos, elements)
                    } else {
                        stack(item).1
                    };
                    let wanted = ingredient(name).map(|i| (i, count));
                    cells.push((at(pos.y), at(pos.x), wanted));
                } else if !item.is_empty() {
                    output.get_or_insert_with(|| stack(item));
                }
            }
            // a recipe of the mod's own kind says so above the arrow
            Element::Hypertext {
                pos, name, text, ..
            } if near(pos) && name == "custom_rcp" => {
                method = lines(text).pop();
            }
            // the others have a small icon, shapeless or cooking, with a tooltip
            Element::Tooltip {
                target: TooltipTarget::Area { pos, size },
                text,
                ..
            } if near(pos) && (size.w - 0.5).abs() < 0.01 && (size.h - 0.5).abs() < 0.01 => {
                method = method.or_else(|| Some(plain(text)));
            }
            _ => {}
        }
    }
    cells.sort_by_key(|&(y, x, _)| (y, x));
    let mut columns: Vec<i32> = cells.iter().map(|&(_, x, _)| x).collect();
    columns.sort_unstable();
    columns.dedup();
    Some(Recipe {
        method: method.unwrap_or_else(|| "Crafting".to_string()),
        output: output?,
        width: columns.len(),
        ingredients: cells.into_iter().map(|(.., i)| i).collect(),
    })
}

/// Reads the page about an item. `None` if the form is not one.
pub fn item_page(formspec: &str) -> Option<ItemPage> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    // the button back to the item list is what makes the page
    elements
        .iter()
        .find(|e| matches!(e, Element::ImageButton { name, .. } if name == "exit"))?;
    // the picture of the item, top right, has its whole name; the label with
    // its name cuts a long one short, but is there for an item that has a 3D
    // model in place of a picture
    let picture = elements.iter().find_map(|e| match e {
        Element::ItemImage { pos, item, .. } if pos.x > 8.0 && pos.y < 1.0 => Some(item.clone()),
        _ => None,
    });
    let label = || {
        elements.iter().find_map(|e| match e {
            Element::Label { text, .. } if text.starts_with(NAME_COLOR) => Some(plain(text)),
            _ => None,
        })
    };
    let item = picture.or_else(label)?;
    // the panels' arrows, which are to the right of the one by the crafting
    // grid of the player
    let arrows: Vec<Pos> = elements
        .iter()
        .filter_map(|e| match e {
            Element::Image { pos, texture, .. } if texture == "i3_arrow.png" && pos.x > 8.0 => {
                Some(*pos)
            }
            _ => None,
        })
        .collect();
    let panel = |word: &str, nothing: &str| -> Option<Panel> {
        let numbers = elements.iter().find_map(|e| match e {
            Element::Hypertext {
                pos, name, text, ..
            } if name == "rcp_num" => {
                // "Recipe 1 of 5"
                let words = lines(text).join(" ");
                let mut words = words.split_whitespace();
                (words.next()? == word).then_some(())?;
                let number = words.next()?.parse().ok()?;
                (words.next()? == "of").then_some(())?;
                Some((*pos, number, words.next()?.parse().ok()?))
            }
            _ => None,
        });
        let Some((pos, number, of)) = numbers else {
            let empty = elements.iter().any(|e| {
                matches!(e, Element::Button { name, label, .. }
                    if name == "no_rcp" && plain(label) == nothing)
            });
            return empty.then_some(Panel {
                number: 0,
                of: 0,
                recipe: None,
            });
        };
        let arrow = arrows
            .iter()
            .find(|a| (pos.y - a.y - NUMBERS_BELOW_ARROW).abs() < 0.3);
        Some(Panel {
            number,
            of,
            recipe: arrow.and_then(|&a| recipe_at(a, &elements)),
        })
    };
    Some(ItemPage {
        item,
        recipes: panel("Recipe", "No recipes")?,
        usages: panel("Usage", "No usages")?,
    })
}

/// Whether the search box is open, which is where the search typed shows.
fn search_box_open(formspec: &str) -> bool {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    elements
        .iter()
        .any(|e| matches!(e, Element::Field { name, .. } if name == "filter"))
}

/// A search every item matches, its name having a `:`. With the search box
/// empty the mod hides some items, and folds the variants of others under
/// one, which a search does not.
const EVERY_ITEM: &str = ":";

/// The mod's functions, from [`Client::i3`]. Each presses the buttons a
/// player would and reads the forms the server answers with, so each step
/// takes a round trip; [`ReplyTiming::limit`] is the most one waits. Events
/// read meanwhile still come from [`Client::next_event`].
///
/// The mod lists an item only if it has a recipe or a usage, unless the
/// player is in creative mode, where pressing an item gives it and shows
/// nothing: do not use these there.
#[derive(Debug)]
pub struct I3<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> I3<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    fn form(&self) -> Result<&str, ModError> {
        let form = self.client.session().inventory_formspec().unwrap_or("");
        if item_list(form).is_none() && item_page(form).is_none() {
            return Err(ModError::NotAvailable);
        }
        Ok(form)
    }

    /// Searches for `text`, leaving the item list at its first page.
    async fn browse(&mut self, text: &str, timing: ReplyTiming) -> Result<String, ClientError> {
        let form = self.form()?;
        if item_page(form).is_some() {
            self.client
                .inventory_form_after(&[("exit", "")], timing, |f| item_list(f).is_some())
                .await?;
        }
        // the search box shows what was searched for, once it is open
        if !search_box_open(self.client.session().inventory_formspec().unwrap_or("")) {
            self.client
                .inventory_form_after(&[("enable_search", "")], timing, search_box_open)
                .await?;
        }
        let wanted = text.to_lowercase();
        let fields = [
            ("filter", text),
            ("search", ""),
            ("key_enter_field", "filter"),
        ];
        let found = |form: &str| item_list(form).is_some_and(|l| l.filter == wanted);
        let form = self
            .client
            .inventory_form_after(&fields, timing, found)
            .await?;
        // a search starts at the first page, but the one before may be shown
        // already, with the same words
        let mut list = item_list(&form).ok_or(ModError::NoAnswer)?;
        let mut form = form;
        while list.page != 1 {
            let shown = list.page;
            let moved = |f: &str| item_list(f).is_some_and(|l| l.page != shown);
            form = self
                .client
                .inventory_form_after(&[("next_page", "")], timing, moved)
                .await?;
            list = item_list(&form).ok_or(ModError::NoAnswer)?;
        }
        Ok(form)
    }

    /// Searches the item browser, over all items, and reads every page: the
    /// items whose name or description holds `text`, or every item the
    /// browser lists for an empty `text`.
    pub async fn search_items(
        &mut self,
        text: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<String>, ClientError> {
        let text = if text.is_empty() { EVERY_ITEM } else { text };
        let mut form = self.browse(text, timing).await?;
        let mut found = Vec::new();
        loop {
            let list = item_list(&form).ok_or(ModError::NoAnswer)?;
            found.extend(list.items);
            if list.page >= list.pages {
                return Ok(found);
            }
            let next = |f: &str| item_list(f).is_some_and(|l| l.page == list.page + 1);
            form = self
                .client
                .inventory_form_after(&[("next_page", "")], timing, next)
                .await?;
        }
    }

    /// Opens the page about `item`, at its first recipe and usage.
    /// [`ModError::NoItem`] if the mod does not list it.
    async fn open(&mut self, item: &str, timing: ReplyTiming) -> Result<ItemPage, ClientError> {
        let mut form = self.browse(item, timing).await?;
        loop {
            let list = item_list(&form).ok_or(ModError::NoAnswer)?;
            if list.items.iter().any(|i| i == item) {
                break;
            }
            if list.page >= list.pages {
                return Err(ModError::NoItem.into());
            }
            let next = |f: &str| item_list(f).is_some_and(|l| l.page == list.page + 1);
            form = self
                .client
                .inventory_form_after(&[("next_page", "")], timing, next)
                .await?;
        }
        let about = |f: &str| item_page(f).is_some_and(|p| p.is_about(item));
        let form = self
            .client
            .inventory_form_after(&[(item, "")], timing, about)
            .await?;
        Ok(item_page(&form).ok_or(ModError::NoAnswer)?)
    }

    /// Every recipe of one panel of `item`'s page, in its order, those
    /// that are recipes.
    async fn all_of(
        &mut self,
        item: &str,
        usages: bool,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        let mut page = self.open(item, timing).await?;
        let (next, panel): (&str, fn(&ItemPage) -> &Panel) = if usages {
            ("next_usage", |p| &p.usages)
        } else {
            ("next_recipe", |p| &p.recipes)
        };
        let of = panel(&page).of;
        let mut found = Vec::new();
        for number in 1..=of {
            found.extend(panel(&page).recipe.clone());
            if number == of {
                break;
            }
            let moved = |f: &str| {
                item_page(f).is_some_and(|p| p.is_about(item) && panel(&p).number == number + 1)
            };
            let form = self
                .client
                .inventory_form_after(&[(next, "")], timing, moved)
                .await?;
            page = item_page(&form).ok_or(ModError::NoAnswer)?;
        }
        Ok(found)
    }

    /// The ways to make `item`; empty if there are none. What the mod lists
    /// as the way to get an item from the ground is among them. Announced as
    /// [`Event::RecipesRead`].
    pub async fn recipes(
        &mut self,
        item: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        let recipes = self.all_of(item, false, timing).await?;
        self.client.announce(Event::RecipesRead {
            item: item.to_string(),
            recipes: recipes.clone(),
        });
        Ok(recipes)
    }

    /// The recipes `item` is an ingredient of. What `item` burns for is not
    /// among them.
    pub async fn usages(
        &mut self,
        item: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        self.all_of(item, true, timing).await
    }

    /// Has the mod craft `times` of `item` by the recipe at `recipe` in what
    /// [`recipes`](Self::recipes) returns, from what the player carries, as
    /// its "Quick Crafting" does: the ingredients go and the product comes
    /// at once, with no craft grid. Returns once the server has sent the new
    /// inventory. [`ModError::NoItem`] if the ingredients are not carried
    /// (the mod then offers no crafting), and [`ModError::NoAnswer`] if the
    /// inventory did not change: the mod only crafts what a crafting grid
    /// would, and takes the group's items it finds first.
    pub async fn craft(
        &mut self,
        item: &str,
        recipe: usize,
        times: u16,
        timing: ReplyTiming,
    ) -> Result<(), ClientError> {
        let mut page = self.open(item, timing).await?;
        if recipe >= page.recipes.of {
            return Err(ModError::NoRecipe.into());
        }
        while page.recipes.number != recipe + 1 {
            let shown = page.recipes.number;
            let moved = |f: &str| item_page(f).is_some_and(|p| p.recipes.number != shown);
            let form = self
                .client
                .inventory_form_after(&[("next_recipe", "")], timing, moved)
                .await?;
            page = item_page(&form).ok_or(ModError::NoAnswer)?;
        }
        let offered = |f: &str| f.contains(";crafting_rcp;");
        let form = self.client.session().inventory_formspec().unwrap_or("");
        if !offered(form) {
            return Err(ModError::NoItem.into());
        }
        // the button for crafting is behind the one for the panel
        let opened = |f: &str| f.contains(";craft_rcp;");
        self.client
            .inventory_form_after(&[("crafting_rcp", "")], timing, opened)
            .await?;
        if times > 1 {
            let count = format!("CHG:{times}");
            self.client
                .send_inventory_fields(&[("scrbar_rcp", &count)])
                .await?;
        }
        let before = self.client.session().inventory().clone();
        self.client
            .send_inventory_fields(&[("craft_rcp", "")])
            .await?;
        self.client
            .wait_until(timing.limit, |s| *s.inventory() != before)
            .await
    }

    /// Reads the recipes of every item: those the browser lists, and any
    /// further item a recipe takes or makes. Items for which `skip` says so
    /// are left out, such as those already known. An item without a recipe is
    /// in the result with an empty list.
    ///
    /// This is a few round trips per item, so it takes a while. Each item is
    /// announced as it is read ([`Event::RecipesRead`]), so an observer such
    /// as a recorder keeps what was read even if it stops early.
    pub async fn collect_recipes(
        &mut self,
        skip: impl Fn(&str) -> bool,
        timing: ReplyTiming,
    ) -> Result<Vec<(String, Vec<Recipe>)>, ClientError> {
        let mut waiting: VecDeque<String> = self.search_items("", timing).await?.into();
        let mut seen: HashSet<String> = waiting.iter().cloned().collect();
        let mut collected = Vec::new();
        while let Some(item) = waiting.pop_front() {
            if skip(&item) {
                continue;
            }
            let recipes = match self.recipes(&item, timing).await {
                Ok(recipes) => recipes,
                // an item the mod does not list has no recipe to read
                Err(ClientError::Mod(ModError::NoItem)) => Vec::new(),
                Err(e) => return Err(e),
            };
            let named = recipes.iter().flat_map(|recipe| {
                let taken = recipe
                    .ingredients
                    .iter()
                    .flatten()
                    .filter_map(|(i, _)| match i {
                        Ingredient::Item(name) => Some(name),
                        Ingredient::Group(_) => None,
                    });
                taken.chain([&recipe.output.0])
            });
            for name in named {
                if seen.insert(name.clone()) {
                    waiting.push_back(name.clone());
                }
            }
            collected.push((item, recipes));
        }
        Ok(collected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::Ingredient;

    const ESC: char = '\x1b';

    fn t(text: &str) -> String {
        format!("{ESC}(T@i3){text}{ESC}E")
    }

    /// "Recipe 2 of 5" as the server sends it, the numbers being arguments.
    fn count(word: &str, n: usize, of: usize) -> String {
        format!("{ESC}(T@i3){word} {ESC}F{n}{ESC}E of {ESC}F{of}{ESC}E{ESC}E")
    }

    /// The browser of the form, with `items` and the page `page` of `pages`.
    fn list(filter: &str, items: &[&str], page: usize, pages: usize) -> String {
        let mut form = String::from(
            "formspec_version[6]size[18.23,12]no_prepend[]\
             button[0,0;5.7,0.5;player_name;probe]",
        );
        if !filter.is_empty() {
            form += &format!("field[11.08,0.2;3.35,0.6;filter;;{filter}]");
        }
        form += "image_button[10.58,0.32;0.35,0.35;;search;]\
                 image_button[15.5,0.3;0.35,0.35;;prev_page;]";
        form += &format!(
            "button[16.03,0.14;1.48,0.7;pagenum;{ESC}(c@#ffd866){page}{ESC}(c@#fff) / {pages}]"
        );
        form += "image_button[17.68,0.3;0.35,0.35;;next_page;]";
        for (i, item) in items.iter().enumerate() {
            let x = 10.51 + 0.955 * (i % 8) as f32;
            let y = 0.92 + 0.955 * (i / 8) as f32;
            form += &format!("item_image_button[{x},{y};0.85,0.85;{item};{item};]");
        }
        form
    }

    /// A cell of a recipe's grid: where, what it shows, and its name.
    fn cell(x: f32, y: f32, item: &str, name: &str) -> String {
        format!("item_image_button[{x},{y};1.1,1.1;{item};{name};]")
    }

    fn group(x: f32, y: f32, group: &str, shown: &str) -> String {
        cell(x, y, "", &format!("group!{group}!{shown}"))
    }

    /// The panel of a recipe at `top` (its arrow is 1.21 down from its first
    /// row): the cells, an arrow, the output, the numbers under them.
    fn panel(top: f32, word: &str, n: usize, of: usize, cells: &str, output: &str) -> String {
        let arrow = top + 1.21;
        let mut form = String::new();
        form += cells;
        form += &format!("image[14.23,{arrow};1,1;i3_arrow.png]");
        form += output;
        form += &format!(
            "hypertext[14.18,{};3,0.6;rcp_num;<global size=16><right>{}</right>]",
            arrow + 1.84,
            count(word, n, of)
        );
        form
    }

    /// The page about an item, with the two panels given.
    fn page(item: &str, recipes: &str, usages: &str) -> String {
        format!(
            "formspec_version[6]size[18.23,12]\
             image_button[10.53,0.2;0.4,0.4;;fav;]image_button[10.58,0.8;0.4,0.4;;exit;]\
             label[11.18,0.47;Some Item]\
             label[11.18,0.97;{ESC}(c@#7bf){item}{ESC}(c@#fff)]\
             item_image[17.03,0.17;1.1,1.1;{item}]\
             image[3.47,2.69;0.85,0.85;i3_arrow.png]{recipes}{usages}"
        )
    }

    /// Two wood planks in a column make four sticks (one cell here).
    fn sticks() -> String {
        let cells = group(12.93, 2.9, "wood", "default:wood");
        let out = cell(15.54, 2.9, "default:stick 4", "_default:stick");
        panel(1.75, "Recipe", 1, 1, &cells, &out)
    }

    /// A stone hoe: two stone and two sticks in two columns and three rows.
    fn hoe() -> String {
        let cells = [
            group(11.73, 5.895, "stone", "default:stone"),
            group(12.93, 5.895, "stone", "default:stone"),
            cell(11.73, 7.045, "", ""),
            cell(12.93, 7.045, "default:stick", "group!stick!default:stick"),
            cell(11.73, 8.195, "", ""),
            cell(12.93, 8.195, "default:stick", "group!stick!default:stick"),
        ]
        .concat();
        let out = cell(15.54, 7.045, "farming:hoe_stone", "_farming:hoe_stone");
        panel(5.895, "Usage", 1, 46, &cells, &out)
    }

    fn no(what: &str, y: f32) -> String {
        format!("button[10.33,{y};7.8,1;no_rcp;{}]", t(what))
    }

    fn group_of(name: &str) -> Option<(Ingredient, u16)> {
        Some((Ingredient::Group(name.into()), 1))
    }

    #[test]
    fn the_item_browser_is_read() {
        let form = list("", &["default:pick_wood", "default:pick_steel"], 2, 3);
        assert_eq!(
            item_list(&form),
            Some(ItemList {
                filter: String::new(),
                items: vec!["default:pick_wood".into(), "default:pick_steel".into()],
                page: 2,
                pages: 3
            })
        );
        // with the search box open, which has what was searched for
        let form = list("pick_", &["default:pick_wood"], 1, 1);
        let read = item_list(&form).unwrap();
        assert_eq!(
            (read.filter.as_str(), read.page, read.pages),
            ("pick_", 1, 1)
        );
        // an item's page and other forms have no browser
        assert_eq!(item_list(&page("default:stick", &sticks(), &hoe())), None);
        assert_eq!(
            item_list("size[8,9]list[current_player;main;0,0;8,4;]"),
            None
        );
        assert_eq!(item_list(""), None);
    }

    #[test]
    fn an_items_recipes_and_usages_are_read() {
        let form = page("default:stick", &sticks(), &hoe());
        let read = item_page(&form).unwrap();
        assert_eq!(read.item, "default:stick");
        assert_eq!((read.recipes.number, read.recipes.of), (1, 1));
        assert_eq!(
            read.recipes.recipe,
            Some(Recipe {
                method: "Crafting".into(),
                output: ("default:stick".into(), 4),
                width: 1,
                ingredients: vec![group_of("wood")],
            })
        );
        assert_eq!((read.usages.number, read.usages.of), (1, 46));
        assert_eq!(
            read.usages.recipe,
            Some(Recipe {
                method: "Crafting".into(),
                output: ("farming:hoe_stone".into(), 1),
                width: 2,
                ingredients: vec![
                    group_of("stone"),
                    group_of("stone"),
                    None,
                    group_of("stick"),
                    None,
                    group_of("stick"),
                ],
            })
        );
    }

    #[test]
    fn a_long_name_is_read_whole_though_the_label_cuts_it() {
        // the mod shortens the label to fit, and the picture has the name
        let long = "stairs:stair_inner_desert_stone_block";
        let form = page(long, &sticks(), &hoe());
        let cut = form.replace(
            &format!("{ESC}(c@#7bf){long}"),
            &format!("{ESC}(c@#7bf)stairs:stair_inner_desert_stone_..."),
        );
        assert_ne!(cut, form);
        assert_eq!(item_page(&cut).unwrap().item, long);
    }

    #[test]
    fn an_item_drawn_as_a_model_is_named_by_its_label() {
        // a boat has a 3D model in place of the picture
        let form = page("boats:boat", &sticks(), &hoe());
        let model = form.replace("item_image[17.03,0.17;1.1,1.1;boats:boat]", "");
        assert_ne!(model, form);
        let read = item_page(&model).unwrap();
        assert_eq!(read.item, "boats:boat");
        assert!(read.is_about("boats:boat") && !read.is_about("boats:boat2"));
        // and when the label is cut short too, the name that is there is a start
        let long = "stairs:stair_inner_desert_stone_block";
        let form =
            page(long, &sticks(), &hoe()).replace(long, "stairs:stair_inner_desert_stone_...");
        let form = form.replace(
            "item_image[17.03,0.17;1.1,1.1;stairs:stair_inner_desert_stone_...]",
            "",
        );
        let read = item_page(&form).unwrap();
        assert!(read.item.ends_with("..."));
        assert!(read.is_about(long));
        assert!(!read.is_about("stairs:stair_outer_desert_stone_block"));
    }

    #[test]
    fn the_counts_of_the_cells_are_read() {
        // a plain cell has its count after the item; a group cell that is
        // drawn as an animation shows no item, and its count in a label at
        // its lower right, beside the `G`
        let cells = [
            cell(11.73, 2.9, "default:cobble 2", "default:cobble"),
            group(12.93, 2.9, "wood", "default:wood"),
            "label[13.38,3.08;
G]label[13.73,3.8;3]"
                .to_string(),
        ]
        .concat();
        let out = cell(15.54, 2.9, "default:furnace", "_default:furnace");
        let recipe = panel(1.75, "Recipe", 1, 1, &cells, &out);
        let form = page("default:furnace", &recipe, &hoe());
        let read = item_page(&form).unwrap();
        assert_eq!(
            read.recipes.recipe.unwrap().ingredients,
            vec![
                Some((Ingredient::Item("default:cobble".into()), 2)),
                Some((Ingredient::Group("wood".into()), 3)),
            ]
        );
        // a group cell with no number takes one
        assert_eq!(
            read.usages.recipe.unwrap().ingredients[0],
            group_of("stone")
        );
    }

    #[test]
    fn a_panel_with_nothing_says_so() {
        let form = page("default:furnace", &sticks(), &no("No usages", 7.17));
        let read = item_page(&form).unwrap();
        assert_eq!(read.recipes.number, 1);
        assert_eq!((read.usages.number, read.usages.of), (0, 0));
        assert_eq!(read.usages.recipe, None);
        // and the other way: nothing makes it
        let form = page("default:dirt", &no("No recipes", 2.3), &hoe());
        let read = item_page(&form).unwrap();
        assert_eq!((read.recipes.number, read.recipes.of), (0, 0));
        assert_eq!(read.usages.of, 46);
        assert!(read.usages.recipe.is_some());
    }

    #[test]
    fn a_fuel_is_a_usage_that_is_not_a_recipe() {
        // the item and an arrow, but no output
        let cells = cell(12.93, 7.045, "default:stick", "default:stick");
        let burns = panel(5.895, "Usage", 2, 46, &cells, "");
        let form = page("default:stick", &sticks(), &burns);
        let read = item_page(&form).unwrap();
        assert_eq!((read.usages.number, read.usages.of), (2, 46));
        assert_eq!(read.usages.recipe, None);
    }

    #[test]
    fn how_a_recipe_is_made_is_read_from_its_icon_or_its_label() {
        // shapeless: a small icon with a tooltip, next to the output
        let tip = format!(
            "tooltip[17.62,3.8;0.5,0.5;{};#32333899;#fff]",
            t("Shapeless")
        );
        let form = page("default:stick", &format!("{}{tip}", sticks()), &hoe());
        let read = item_page(&form).unwrap();
        assert_eq!(read.recipes.recipe.unwrap().method, "Shapeless");
        assert_eq!(read.usages.recipe.unwrap().method, "Crafting");
        // one of a mod's own kinds, named in a label above the arrow
        let custom = format!(
            "hypertext[15.03,1.62;3,1;custom_rcp;<right><i><global size=16>{} <global size=15>{}</i></right>]",
            t("Custom recipe"),
            t("Digging")
        );
        let form = page(
            "default:dirt",
            &format!("{}{custom}", sticks()),
            &no("No usages", 7.17),
        );
        let read = item_page(&form).unwrap();
        assert_eq!(read.recipes.recipe.unwrap().method, "Digging");
    }

    #[test]
    fn other_forms_are_not_an_items_page() {
        assert_eq!(item_page(""), None);
        assert_eq!(item_page(&list("", &["default:stick"], 1, 1)), None);
        assert_eq!(item_page("size[8,9]image_button[0,0;1,1;;exit;]"), None);
    }
}
