//! The forms of the `unified_inventory` mod.
//!
//! The mod replaces the player's inventory form (`Session::inventory_formspec`)
//! and answers each button with a new one: an item browser with a search box,
//! and a crafting guide.

use std::collections::{HashSet, VecDeque};

use ferris_luanti_proto::formspec::{Element, FieldKind, Formspec};
use ferris_luanti_proto::text::{translate_without_catalog, unescape_enriched};

use super::{Ingredient, ModError, Recipe};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Event};

/// What a crafting guide page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidePage {
    /// The item it is about.
    pub item: String,
    /// Whether it shows how to make the item, and not what the item is used
    /// for.
    pub shows_recipes: bool,
    /// The recipe shown, counting from 1.
    pub alternate: usize,
    /// How many there are; 0 if there are none.
    pub alternates: usize,
    /// The recipe shown.
    pub recipe: Option<Recipe>,
}

/// What the item browser shows.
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

fn plain(text: &str) -> String {
    unescape_enriched(&translate_without_catalog(text))
}

/// Every element, those inside containers too.
fn flatten<'a>(elements: &'a [Element], into: &mut Vec<&'a Element>) {
    for element in elements {
        match element {
            Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                flatten(elements, into);
            }
            other => into.push(other),
        }
    }
}

/// The name of an item's button in the item browser.
pub fn button_for(item: &str) -> String {
    let mut name = String::from("item_button_");
    for c in item.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else {
            name.push_str(&format!("_{}_", u32::from(c)));
        }
    }
    name
}

/// Undoes the mod's escaping of a name in a button name.
fn unmangle(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('_') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let code = after
            .find('_')
            .and_then(|end| Some((end, after[..end].parse::<u8>().ok()?)));
        match code {
            Some((end, byte)) => {
                out.push(char::from(byte));
                rest = &after[end + 1..];
            }
            None => {
                out.push('_');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// An item and count from an item string such as `default:stick 4`.
fn stack(item: &str) -> (String, u16) {
    let mut words = item.split(' ');
    let name = words.next().unwrap_or("").to_string();
    let count = words.next().and_then(|n| n.parse().ok()).unwrap_or(1);
    (name, count)
}

/// `i of n` after `prefix`.
fn of(text: &str, prefix: &str) -> Option<(usize, usize)> {
    let (i, n) = text.strip_prefix(prefix)?.split_once(" of ")?;
    Some((i.trim().parse().ok()?, n.trim().parse().ok()?))
}

/// A search every item matches, its name having a `:`. With the search box
/// empty the mod leaves some groups, such as stairs, out of the list.
const EVERY_ITEM: &str = ":";

/// Whether the "All Items" category is the one open: its button is drawn
/// larger than the others. `None` if the form does not show it.
pub fn all_items_selected(formspec: &str) -> Option<bool> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    let mut all = None;
    let mut others = 0.0_f32;
    for element in elements {
        let (name, width) = match element {
            Element::ImageButton { name, size, .. }
            | Element::ItemImageButton { name, size, .. } => (name, size.w),
            _ => continue,
        };
        if name == "category_all" {
            all = Some(width);
        } else if name.starts_with("category_") {
            others = others.max(width);
        }
    }
    Some(all? >= others)
}

/// Whether the form is a crafting guide page, about an item or not.
pub fn is_guide_page(formspec: &str) -> bool {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    elements
        .iter()
        .any(|e| matches!(e, Element::Label { text, .. } if plain(text) == "Crafting Guide"))
}

/// Reads a crafting guide page. `None` if the form is not one, or shows no
/// item yet.
pub fn guide_page(formspec: &str) -> Option<GuidePage> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    let labels: Vec<String> = elements
        .iter()
        .filter_map(|e| match e {
            Element::Label { text, .. } => Some(plain(text)),
            _ => None,
        })
        .collect();
    if !labels.iter().any(|l| l == "Crafting Guide") {
        return None;
    }
    let arrow = elements.iter().find_map(|e| match e {
        Element::Image { pos, texture, .. } if texture == "ui_crafting_arrow.png" => Some(pos.x),
        _ => None,
    })?;
    let texts = elements.iter().filter_map(|e| match e {
        Element::Field {
            kind: FieldKind::TextArea,
            label,
            default,
            ..
        } => Some((plain(label), plain(default))),
        _ => None,
    });
    let mut heading = None;
    let mut method = String::new();
    for (label, default) in texts {
        if label.is_empty() {
            method = default;
        } else {
            heading = Some(label);
        }
    }
    // "Result: Description (name)"
    let heading = heading?;
    // an item the game does not know is shown by its name alone
    let item = match heading.rsplit_once('(') {
        Some((_, name)) => name.strip_suffix(')')?,
        None => heading.split_once(": ")?.1,
    };
    let item = item.to_string();
    let shows_recipes = heading.starts_with("Result");

    let none = labels.iter().any(|l| l == "No recipes" || l == "No usages");
    let (alternate, alternates) = labels
        .iter()
        .find_map(|l| of(l, "Recipe ").or_else(|| of(l, "Usage ")))
        .unwrap_or(if none { (0, 0) } else { (1, 1) });

    let mut output = None;
    // each cell of the grid: where it is, and what goes in it
    let mut cells: Vec<(i32, i32, Option<Ingredient>)> = Vec::new();
    let at = |v: f32| (v * 100.0).round() as i32;
    for element in &elements {
        match element {
            Element::ItemImageButton {
                pos, item, name, ..
            } => {
                // recipe buttons start with their position
                let Some((unique, mangled)) = name.split_once("_item_button_") else {
                    continue;
                };
                if !unique.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if pos.x > arrow {
                    output.get_or_insert_with(|| stack(item));
                } else {
                    let wanted = stack(&unmangle(mangled)).0;
                    let ingredient = match wanted.strip_prefix("group:") {
                        Some(group) => Ingredient::Group(group.to_string()),
                        None => Ingredient::Item(wanted),
                    };
                    cells.push((at(pos.y), at(pos.x), Some(ingredient)));
                }
            }
            Element::ImageButton { pos, texture, .. }
                if texture == "ui_blank_image.png" && pos.x < arrow =>
            {
                cells.push((at(pos.y), at(pos.x), None));
            }
            _ => {}
        }
    }
    cells.sort_by_key(|&(y, x, _)| (y, x));
    let mut columns: Vec<i32> = cells.iter().map(|&(_, x, _)| x).collect();
    columns.sort_unstable();
    columns.dedup();
    let recipe = output.filter(|_| !none).map(|output| Recipe {
        method,
        output,
        width: columns.len(),
        ingredients: cells.into_iter().map(|(.., i)| i).collect(),
    });
    Some(GuidePage {
        item,
        shows_recipes,
        alternate,
        alternates,
        recipe,
    })
}

/// Reads the item browser. `None` if the form has none.
pub fn item_list(formspec: &str) -> Option<ItemList> {
    let formspec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&formspec.elements, &mut elements);
    let mut searchable = false;
    let mut list = ItemList {
        filter: String::new(),
        items: Vec::new(),
        page: 1,
        pages: 1,
    };
    for element in elements {
        match element {
            Element::ImageButton { name, label, .. } => {
                searchable |= name == "searchbutton";
                if name == "page_number"
                    && let Some((page, pages)) = of(&plain(label), "Page: ")
                {
                    (list.page, list.pages) = (page, pages);
                }
            }
            Element::ItemImageButton { name, .. } => {
                if let Some(mangled) = name.strip_prefix("item_button_") {
                    list.items.push(unmangle(mangled));
                }
            }
            Element::Label { text, .. } => {
                if let Some(filter) = plain(text).strip_prefix("Filter: ") {
                    list.filter = filter.to_string();
                }
            }
            _ => {}
        }
    }
    searchable.then_some(list)
}

/// The mod's functions, from [`Client::unified_inventory`]. Each presses the
/// buttons a player would and reads the forms the server answers with, so
/// each step takes a round trip; [`ReplyTiming::limit`] is the most one waits.
/// Events read meanwhile still come from [`Client::next_event`].
#[derive(Debug)]
pub struct UnifiedInventory<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> UnifiedInventory<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    fn form(&self) -> Result<&str, ClientError> {
        let form = self.client.session().inventory_formspec().unwrap_or("");
        if item_list(form).is_none() && !is_guide_page(form) {
            return Err(ModError::NotAvailable.into());
        }
        Ok(form)
    }

    /// Searches the item browser, over all items, and reads every page: the
    /// items whose name or description holds `text`, or every item the
    /// browser lists for an empty `text`. A server set to hide uncraftable
    /// items does not list those.
    pub async fn search_items(
        &mut self,
        text: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<String>, ClientError> {
        let form = self.form()?;
        if all_items_selected(form) == Some(false) {
            let all = |form: &str| all_items_selected(form) == Some(true);
            self.client
                .inventory_form_after(&[("category_all", "")], timing, all)
                .await?;
        }
        let text = if text.is_empty() { EVERY_ITEM } else { text };
        let filtered = |form: &str| item_list(form).is_some_and(|l| l.filter == text);
        let fields = [("searchbox", text), ("searchbutton", "")];
        let fields: &[(&str, &str)] = &fields;
        self.client
            .inventory_form_after(fields, timing, filtered)
            .await?;
        let at = |page: usize| move |form: &str| item_list(form).is_some_and(|l| l.page == page);
        let mut form = self
            .client
            .inventory_form_after(&[("start_list", "")], timing, at(1))
            .await?;
        let mut found = Vec::new();
        loop {
            let list = item_list(&form).ok_or(ModError::NoAnswer)?;
            found.extend(list.items);
            if list.page >= list.pages {
                return Ok(found);
            }
            form = self
                .client
                .inventory_form_after(&[("forward1", "")], timing, at(list.page + 1))
                .await?;
        }
    }

    /// The crafting guide's page about `item`, showing recipes or usages.
    async fn guide(
        &mut self,
        item: &str,
        recipes: bool,
        timing: ReplyTiming,
    ) -> Result<GuidePage, ClientError> {
        self.form()?;
        // in creative mode an item pressed elsewhere is given, not shown
        self.client
            .inventory_form_after(&[("craftguide", "")], timing, is_guide_page)
            .await?;
        let button = button_for(item);
        let press = [(button.as_str(), "")];
        let about = |form: &str| guide_page(form).is_some_and(|p| p.item == item);
        let mut form = self
            .client
            .inventory_form_after(&press, timing, about)
            .await?;
        if guide_page(&form).is_some_and(|p| p.shows_recipes != recipes) {
            // pressing the item shown turns the page round
            let turned = |form: &str| {
                guide_page(form).is_some_and(|p| p.item == item && p.shows_recipes == recipes)
            };
            form = self
                .client
                .inventory_form_after(&press, timing, turned)
                .await?;
        }
        guide_page(&form).ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Every recipe the guide has on `item`'s page, in its order.
    async fn all_alternates(
        &mut self,
        item: &str,
        recipes: bool,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        let mut page = self.guide(item, recipes, timing).await?;
        let mut found = vec![None; page.alternates];
        for _ in 0..page.alternates {
            if let Some(slot) = found.get_mut(page.alternate.saturating_sub(1)) {
                slot.clone_from(&page.recipe);
            }
            if page.alternates < 2 {
                break;
            }
            let shown = page.alternate;
            let next = |form: &str| guide_page(form).is_some_and(|p| p.alternate != shown);
            let form = self
                .client
                .inventory_form_after(&[("alternate", "")], timing, next)
                .await?;
            page = guide_page(&form).ok_or(ModError::NoAnswer)?;
        }
        Ok(found.into_iter().flatten().collect())
    }

    /// The ways to make `item`; empty if there are none.
    pub async fn recipes(
        &mut self,
        item: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        let recipes = self.all_alternates(item, true, timing).await?;
        self.client.announce(Event::RecipesRead {
            item: item.to_string(),
            recipes: recipes.clone(),
        });
        Ok(recipes)
    }

    /// The recipes `item` is an ingredient of.
    pub async fn usages(
        &mut self,
        item: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        self.all_alternates(item, false, timing).await
    }

    /// Has the mod move the ingredients for one `item`, by the recipe at
    /// `recipe` in what [`recipes`](Self::recipes) returns, from the
    /// inventory to the craft grid, as its "To craft grid" button does. The
    /// server then sends the inventory; craft with [`Client::craft`]. Nothing
    /// moves if the ingredients are not there.
    pub async fn fill_craft_grid(
        &mut self,
        item: &str,
        recipe: usize,
        timing: ReplyTiming,
    ) -> Result<(), ClientError> {
        let mut page = self.guide(item, true, timing).await?;
        if recipe >= page.alternates {
            return Err(ModError::NoRecipe.into());
        }
        while page.alternate != recipe + 1 {
            let shown = page.alternate;
            let next = |form: &str| guide_page(form).is_some_and(|p| p.alternate != shown);
            let form = self
                .client
                .inventory_form_after(&[("alternate", "")], timing, next)
                .await?;
            page = guide_page(&form).ok_or(ModError::NoAnswer)?;
        }
        self.client
            .send_inventory_fields(&[("craftguide_craft_1", "1")])
            .await
    }

    /// Presses a button that `unified_inventory_plus` adds to the craft page.
    /// The server then sends the inventory, if anything changed.
    async fn press_on_craft_page(
        &mut self,
        button: &str,
        timing: ReplyTiming,
    ) -> Result<(), ClientError> {
        self.form()?;
        let craft_page = |form: &str| form.contains("list[current_player;craft;");
        let form = self
            .client
            .inventory_form_after(&[("craft", "")], timing, craft_page)
            .await?;
        // the mod may be missing, and a server may turn each button off
        let wanted = format!(";{button};");
        if !form.contains(&wanted) {
            return Err(ModError::NotAvailable.into());
        }
        self.client.send_inventory_fields(&[(button, "")]).await
    }

    /// `unified_inventory_plus`: crafts what is in the grid as often as it
    /// can, into the main inventory.
    pub async fn craft_all(&mut self, timing: ReplyTiming) -> Result<(), ClientError> {
        self.press_on_craft_page("craft_craftall", timing).await
    }

    /// `unified_inventory_plus`: returns the grid's items to the inventory.
    pub async fn clear_craft_grid(&mut self, timing: ReplyTiming) -> Result<(), ClientError> {
        self.press_on_craft_page("craft_clear", timing).await
    }

    /// `unified_inventory_plus`: turns the grid a quarter clockwise.
    pub async fn rotate_craft_grid(&mut self, timing: ReplyTiming) -> Result<(), ClientError> {
        self.press_on_craft_page("craft_rotate", timing).await
    }

    /// `unified_inventory_plus`: spreads the grid's items, which must be all
    /// of one kind, over the cells of a pattern. Patterns count from 1 in the
    /// mod's order, which a server may change: 1 is the first cell, 3 the
    /// whole grid and 4 the top row.
    pub async fn organize_craft_grid(
        &mut self,
        pattern: u8,
        timing: ReplyTiming,
    ) -> Result<(), ClientError> {
        let button = format!("craft_organize_{pattern}");
        self.press_on_craft_page(&button, timing).await
    }

    /// Reads the recipes of every item: those the browser lists, over all its
    /// pages and categories, and any further item a recipe takes or makes.
    /// Items for which `skip` says so are left out, such as those already
    /// known. An item without a recipe is in the result with an empty list.
    ///
    /// This is at least one round trip per item, so it takes a while. Each
    /// item is announced as it is read ([`Event::RecipesRead`]), so an
    /// observer such as a recorder keeps what was read even if it stops
    /// early.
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
            let recipes = self.recipes(&item, timing).await?;
            let named = recipes.iter().flat_map(|recipe| {
                let taken = recipe.ingredients.iter().flatten().filter_map(|i| match i {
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
    use crate::mods::{Ingredient, Recipe};

    const ESC: char = '\x1b';

    fn t(text: &str) -> String {
        format!("{ESC}(T@unified_inventory){text}{ESC}E")
    }

    /// One with arguments, each written where its `@n` is.
    fn arg(template: &str, args: &[&str]) -> String {
        let mut text = template.to_string();
        if template.is_empty() {
            text = "@1".into();
        }
        for (i, a) in args.iter().enumerate() {
            text = text.replace(&format!("@{}", i + 1), &format!("{ESC}F{a}{ESC}E"));
        }
        format!("{ESC}(T@unified_inventory){text}{ESC}E")
    }

    /// The parts of a crafting guide page, as the mod lays them out: a wooden
    /// pickaxe with two recipes.
    fn guide(role: &str) -> String {
        let name = arg("", &["Wooden Pickaxe"]);
        let cell = |x: f32, y: f32, item: &str, button: &str| {
            format!("item_image_button[{x},{y};1.2,1.2;{item};{button};]")
        };
        let blank = |x: f32, y: f32| format!("image_button[{x},{y};1.2,1.2;ui_blank_image.png;;]");
        [
            format!("label[0.4,0.4;{}]", t("Crafting Guide")),
            "image[7.05,1.15;1.25,1.25;ui_crafting_arrow.png]".into(),
            format!(
                "textarea[0.3,0.6;10,1;;{}: {name} (default:pick_wood);]",
                t(role)
            ),
            cell(
                8.3,
                1.15,
                "default:pick_wood",
                "8311_item_button_default_58_pick_95_wood",
            ),
            format!("textarea[7.2,2.55;3.1,0.75;;;{}]", t("Crafting")),
            cell(3.3, 1.15, "default:wood", "3311_item_button_group_58_wood"),
            cell(4.55, 1.15, "default:wood", "4511_item_button_group_58_wood"),
            cell(5.8, 1.15, "default:wood", "5811_item_button_group_58_wood"),
            blank(3.3, 2.4),
            cell(
                4.55,
                2.4,
                "default:stick",
                "4524_item_button_default_58_stick",
            ),
            blank(5.8, 2.4),
            blank(3.3, 3.65),
            cell(
                4.55,
                3.65,
                "default:stick",
                "4536_item_button_default_58_stick",
            ),
            blank(5.8, 3.65),
            format!("label[6.0,4.0;{}]", arg("Recipe @1 of @2", &["1", "2"])),
            // the item browser's buttons are not part of the recipe
            "item_image_button[10.75,2.3;0.75,0.75;carts:cart;item_button_carts_58_cart;]".into(),
        ]
        .concat()
    }

    #[test]
    fn a_recipe_page_gives_the_grid_the_result_and_the_alternatives() {
        let page = guide_page(&guide("Result")).unwrap();
        assert_eq!(page.item, "default:pick_wood");
        assert!(page.shows_recipes);
        assert_eq!((page.alternate, page.alternates), (1, 2));
        let wood = Some(Ingredient::Group("wood".into()));
        let stick = Some(Ingredient::Item("default:stick".into()));
        let expected = Recipe {
            method: "Crafting".into(),
            output: ("default:pick_wood".into(), 1),
            width: 3,
            ingredients: vec![
                wood.clone(),
                wood.clone(),
                wood,
                None,
                stick.clone(),
                None,
                None,
                stick,
                None,
            ],
        };
        assert_eq!(page.recipe, Some(expected));
        assert!(!guide_page(&guide("Ingredient")).unwrap().shows_recipes);
    }

    #[test]
    fn a_stack_made_at_once_and_an_item_without_recipes() {
        let stick = format!(
            "label[0.4,0.4;{}]image[7,1;1,1;ui_crafting_arrow.png]\
             textarea[0.3,0.6;10,1;;{}: Stick (default:stick);]\
             item_image_button[8.3,1.15;1.2,1.2;default:stick 4;8311_item_button_default_58_stick;]\
             textarea[7.2,2.55;3.1,0.75;;;{}]\
             item_image_button[5.8,1.15;1.2,1.2;default:wood;5811_item_button_group_58_wood;G]",
            t("Crafting Guide"),
            t("Result"),
            t("Crafting"),
        );
        let page = guide_page(&stick).unwrap();
        assert_eq!((page.alternate, page.alternates), (1, 1));
        let recipe = page.recipe.unwrap();
        assert_eq!(recipe.output, ("default:stick".into(), 4));
        assert_eq!(recipe.width, 1);

        let none = format!(
            "label[0.4,0.4;{}]image[7,1;1,1;ui_crafting_arrow.png]\
             textarea[0.3,0.6;10,1;;{}: Dirt (default:dirt);]label[5,2;{}]\
             item_image_button[8.3,1.15;1.2,1.2;default:dirt;8311_item_button_default_58_dirt;]",
            t("Crafting Guide"),
            t("Result"),
            t("No recipes"),
        );
        let page = guide_page(&none).unwrap();
        assert_eq!((page.item.as_str(), page.alternates), ("default:dirt", 0));
        assert_eq!(page.recipe, None);
    }

    #[test]
    fn the_item_browser_gives_the_items_found_and_the_page() {
        let form = format!(
            "label[10,2;{}: pick]\
             item_image_button[10.75,2.3;0.75,0.75;default:pick_wood;item_button_default_58_pick_95_wood;]\
             item_image_button[11.6,2.3;0.75,0.75;default:pick_stone;item_button_default_58_pick_95_stone;]\
             image_button[11.6,11.8;3,0.4;;page_number;{}: {};false;false;]\
             image_button[15,10;1,1;x.png;searchbutton;]",
            t("Filter"),
            t("Page"),
            arg("@1 of @2", &["2", "3"]),
        );
        let list = item_list(&form).unwrap();
        assert_eq!(list.filter, "pick");
        assert_eq!(list.items, ["default:pick_wood", "default:pick_stone"]);
        assert_eq!((list.page, list.pages), (2, 3));

        let none = format!(
            "label[10,2;{}: zzz]label[10,3;{}]image_button[15,10;1,1;x.png;searchbutton;]",
            t("Filter"),
            t("No matching items"),
        );
        let list = item_list(&none).unwrap();
        assert!(list.items.is_empty());
        assert_eq!((list.page, list.pages), (1, 1));
    }

    #[test]
    fn the_selected_category_is_the_larger_button() {
        // as `formspec_add_categories` draws them: the selected one full size
        let bar = |all: f32, tools: f32| {
            format!(
                "image_button[1,1;{all},{all};ui_category_all.png;category_all;]\
                 item_image_button[2,1;{tools},{tools};default:pick_diamond;category_tools;]"
            )
        };
        assert_eq!(all_items_selected(&bar(0.75, 0.6)), Some(true));
        assert_eq!(all_items_selected(&bar(0.6, 0.75)), Some(false));
        assert_eq!(all_items_selected("size[8,9]"), None);
    }

    #[test]
    fn other_forms_are_not_taken_for_the_mods() {
        assert_eq!(
            guide_page("size[8,9]list[current_player;main;0,5;8,4;]"),
            None
        );
        assert_eq!(item_list("size[8,9]"), None);
    }

    #[test]
    fn item_names_are_escaped_for_buttons_as_the_mod_does_it() {
        assert_eq!(
            button_for("default:pick_wood"),
            "item_button_default_58_pick_95_wood"
        );
        assert_eq!(unmangle("group_58_wood"), "group:wood");
        assert_eq!(unmangle("a_95_b"), "a_b");
    }
}
