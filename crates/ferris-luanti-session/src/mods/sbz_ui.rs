//! The inventory of Skyblock: Zero (`sbz_ui`).
//!
//! The game's inventory is its own mod, a fork of `unified_inventory` that is
//! built with Flow. That has two consequences for a program: a button the
//! game did not name gets a name from its place in the form (`_#` and a
//! number in hexadecimal) that changes with the form, so a button is found by
//! what it shows (the item on it, its tooltip), and the names are read from
//! the form each time.
//!
//! What is read is in English: the server translates the tooltips and labels
//! by the language of the client.

use std::collections::{HashSet, VecDeque};

use ferris_luanti_proto::formspec::{Element, FieldKind, Formspec, Pos, TooltipTarget};

use super::{Ingredient, ItemList, ModError, Recipe, plain, positioned, stack};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Event};

/// What a crafting guide page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidePage {
    /// The item it is about.
    pub item: String,
    /// Whether it shows what the item is an ingredient of, and not how to
    /// make it.
    pub shows_usages: bool,
    /// The recipe shown, counting from 1; 0 if there are none.
    pub alternate: usize,
    /// How many there are.
    pub alternates: usize,
    /// The recipe shown. `None` if there is none, or it is too big for the
    /// page to draw.
    pub recipe: Option<Recipe>,
}

/// Where the form's elements are, in the order they are drawn.
fn laid_out(formspec: &str) -> Vec<(Pos, Element)> {
    let formspec = Formspec::parse(formspec);
    let mut found = Vec::new();
    positioned(&formspec.elements, Pos { x: 0.0, y: 0.0 }, &mut found);
    found
        .into_iter()
        .map(|(pos, element)| (pos, element.clone()))
        .collect()
}

/// Where the browser starts: its label `Page: 1 of 8`, which the game draws
/// after the page of the guide, and the page and how many there are.
fn page_label(elements: &[(Pos, Element)]) -> Option<(usize, usize, usize)> {
    elements.iter().enumerate().find_map(|(at, (_, e))| {
        let Element::Label { text, .. } = e else {
            return None;
        };
        let (page, pages) = plain(text)
            .strip_prefix("Page: ")?
            .split_once(" of ")
            .map(|(a, b)| (a.trim().parse().ok(), b.trim().parse().ok()))?;
        Some((at, page?, pages?))
    })
}

/// The first line of the tooltip of each element, by the element's name.
fn tooltips(elements: &[(Pos, Element)]) -> Vec<(&str, String)> {
    elements
        .iter()
        .filter_map(|(_, e)| match e {
            Element::Tooltip {
                target: TooltipTarget::Element(name),
                text,
                ..
            } => Some((name.as_str(), plain(text).lines().next()?.to_string())),
            _ => None,
        })
        .collect()
}

/// Reads the item browser, which the game shows beside most of its pages.
/// `None` if the form has none.
pub fn item_list(formspec: &str) -> Option<ItemList> {
    let elements = laid_out(formspec);
    let (at, page, pages) = page_label(&elements)?;
    let mut filter = None;
    let mut typed = String::new();
    for (_, element) in &elements {
        match element {
            Element::Label { text, .. } => {
                if let Some(text) = plain(text).strip_prefix("Filter: ") {
                    filter = Some(text.to_string());
                }
            }
            Element::Field { name, default, .. } if name == "searchbox" => typed = plain(default),
            _ => {}
        }
    }
    // the items after the page's label: the grid of the guide is before it
    let items = elements[at..]
        .iter()
        .filter_map(|(_, e)| match e {
            Element::ItemImageButton { item, name, .. }
                if !item.is_empty() && !name.starts_with("category_") =>
            {
                Some(item.clone())
            }
            _ => None,
        })
        .collect();
    // the game cuts a long filter short in its label, `no_suc...`, and has the
    // whole of what was typed in the search box
    let filter = match filter {
        Some(shown) => match shown.strip_suffix("...") {
            Some(start) if typed.starts_with(start) => typed,
            _ => shown,
        },
        None => typed,
    };
    Some(ItemList {
        filter,
        items,
        page,
        pages,
    })
}

/// The groups an ingredient cell stands for, from its tooltip: `Any item
/// belonging to the wood group`, or `... the groups wood and flammable`.
fn groups_in(tooltip: &str) -> Option<String> {
    let rest = tooltip.strip_prefix("Any item belonging to the ")?;
    let groups = rest
        .strip_suffix(" group")
        .or_else(|| rest.strip_prefix("groups "))?;
    Some(groups.replace(" and ", ","))
}

/// Reads a crafting guide page. `None` if the form is not one, or shows no
/// item yet.
///
/// A craft that makes several things is read as the first of them.
pub fn guide_page(formspec: &str) -> Option<GuidePage> {
    let elements = laid_out(formspec);
    // text in a fixed-width type is drawn on a button
    let labelled = |wanted: &str| {
        elements.iter().any(|(_, e)| match e {
            Element::Label { text, .. } | Element::ImageButton { label: text, .. } => {
                plain(text) == wanted
            }
            _ => false,
        })
    };
    if !labelled("Crafting Guide") {
        return None;
    }
    // the text about the item: its heading, and its name after `ID: `
    let (heading, item) = elements.iter().find_map(|(_, e)| match e {
        Element::Field {
            kind: FieldKind::TextArea,
            default,
            ..
        } => {
            let text = plain(default);
            let item = text
                .lines()
                .find_map(|l| l.strip_prefix("ID: "))?
                .to_string();
            Some((text.lines().next()?.to_string(), item))
        }
        _ => None,
    })?;
    let shows_usages = heading.starts_with("Ingredient:");

    // the guide is drawn before the browser
    let guide_end = page_label(&elements).map_or(elements.len(), |(at, ..)| at);
    let guide = &elements[..guide_end];
    let (alternate, alternates) = guide
        .iter()
        .find_map(|(_, e)| match e {
            Element::ImageButton { label, .. } => {
                let (at, of) = plain(label)
                    .split_once('/')
                    .map(|(a, b)| (a.to_string(), b.to_string()))?;
                Some((at.parse().ok()?, of.parse().ok()?))
            }
            _ => None,
        })
        .unwrap_or(if labelled("No recipes") || labelled("No usages") {
            (0, 0)
        } else {
            (1, 1)
        });
    Some(GuidePage {
        item,
        shows_usages,
        alternate,
        alternates,
        recipe: if alternates == 0 {
            None
        } else {
            recipe_of(guide, &tooltips(&elements))
        },
    })
}

/// The recipe in the part of the form that is the guide: the cells left of
/// the arrow, the results right of it, and the type of the craft on it.
fn recipe_of(guide: &[(Pos, Element)], tips: &[(&str, String)]) -> Option<Recipe> {
    let arrow = guide.iter().find_map(|(pos, e)| match e {
        Element::Image { texture, .. } if texture == "ui_crafting_arrow.png" => Some(*pos),
        _ => None,
    })?;
    let tip = |name: &str| {
        tips.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| t.as_str())
    };
    let at = |v: f32| (v * 100.0).round() as i32;
    let mut cells: Vec<(i32, i32, Option<(Ingredient, u16)>)> = Vec::new();
    let mut results: Vec<(i32, i32, (String, u16))> = Vec::new();
    let mut method = None;
    for (pos, element) in guide {
        match element {
            // the categories of the browser are drawn before its page
            Element::ItemImageButton { name, .. } if name.starts_with("category_") => {}
            Element::ItemImageButton {
                item, name, label, ..
            } => {
                if pos.x < arrow.x {
                    let ingredient = (!item.is_empty()).then(|| {
                        let (named, count) = stack(item);
                        let wanted = match label.as_str() {
                            "G" => tip(name)
                                .and_then(groups_in)
                                .map_or(Ingredient::Item(named), Ingredient::Group),
                            _ => Ingredient::Item(named),
                        };
                        (wanted, count)
                    });
                    cells.push((at(pos.y), at(pos.x), ingredient));
                } else if !item.is_empty() {
                    results.push((at(pos.y), at(pos.x), stack(item)));
                }
            }
            // the button on the arrow says what kind of craft it is
            Element::ImageButton { name, .. }
                if pos.x >= arrow.x
                    && pos.x < arrow.x + 1.1
                    && pos.y >= arrow.y
                    && pos.y < arrow.y + 1.1 =>
            {
                method = tip(name).map(str::to_string);
            }
            _ => {}
        }
    }
    cells.sort_by_key(|&(y, x, _)| (y, x));
    results.sort_by_key(|&(y, x, _)| (y, x));
    let mut columns: Vec<i32> = cells.iter().map(|&(_, x, _)| x).collect();
    columns.sort_unstable();
    columns.dedup();
    Some(Recipe {
        method: method.unwrap_or_else(|| "Crafting".to_string()),
        output: results.into_iter().next()?.2,
        width: columns.len(),
        ingredients: cells.into_iter().map(|(.., i)| i).collect(),
    })
}

/// The name of the category button of the browser that is open: the game
/// draws it larger than the others.
pub fn selected_category(formspec: &str) -> Option<String> {
    let mut best: Option<(f32, String)> = None;
    for (_, element) in laid_out(formspec) {
        if let Element::ItemImageButton { size, name, .. } = element
            && name.starts_with("category_")
            && best.as_ref().is_none_or(|(w, _)| size.w > *w)
        {
            best = Some((size.w, name));
        }
    }
    best.map(|(_, name)| name)
}

/// The name of the button whose tooltip is `tooltip`, such as `Search` or
/// `Show next recipe`. `None` if the form has none.
pub fn button_with_tooltip(formspec: &str, tooltip: &str) -> Option<String> {
    let elements = laid_out(formspec);
    tooltips(&elements)
        .into_iter()
        .find(|(_, text)| text == tooltip)
        .map(|(name, _)| name.to_string())
}

/// The name of the button in the item browser that shows `item`.
pub fn button_for_item(formspec: &str, item: &str) -> Option<String> {
    let elements = laid_out(formspec);
    let (at, ..) = page_label(&elements)?;
    elements[at..].iter().find_map(|(_, e)| match e {
        Element::ItemImageButton {
            item: shown, name, ..
        } if shown == item && !name.starts_with("category_") => Some(name.clone()),
        _ => None,
    })
}

/// What the game calls the list of everything, its first category.
const EVERYTHING: &str = "category_most";

/// The mod's functions, from [`Client::sbz_ui`]. Each presses the buttons a
/// player would and reads the forms the server answers with, so each step
/// takes a round trip; [`ReplyTiming::limit`] is the most one waits. Events
/// read meanwhile still come from [`Client::next_event`].
///
/// The game names few of its buttons, so each is found in the current form
/// by its tooltip or the item it shows, which are in English.
#[derive(Debug)]
pub struct SbzUi<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> SbzUi<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    fn current(&self) -> &str {
        self.client.session().inventory_formspec().unwrap_or("")
    }

    /// The form is the game's browser, or its guide.
    fn form(&self) -> Result<&str, ModError> {
        let form = self.current();
        if item_list(form).is_none() && guide_page(form).is_none() {
            return Err(ModError::NotAvailable);
        }
        Ok(form)
    }

    /// Presses the button with `tooltip`, as read from the form now, and
    /// returns the form once `done` accepts it.
    async fn press(
        &mut self,
        tooltip: &str,
        timing: ReplyTiming,
        done: impl Fn(&str) -> bool,
    ) -> Result<String, ClientError> {
        let name = button_with_tooltip(self.current(), tooltip).ok_or(ModError::NotAvailable)?;
        self.client
            .inventory_form_after(&[(&name, "")], timing, done)
            .await
    }

    /// Leaves the list showing the first page of what `text` finds, from the
    /// whole list: its category is the first, and none of an earlier search
    /// is left. The game sends nothing for a search that is already the
    /// one shown, or a reset with nothing to reset.
    async fn browse(&mut self, text: &str, timing: ReplyTiming) -> Result<String, ClientError> {
        self.form()?;
        let in_everything = |f: &str| selected_category(f).as_deref() == Some(EVERYTHING);
        if selected_category(self.current()).is_some() && !in_everything(self.current()) {
            self.client
                .inventory_form_after(&[(EVERYTHING, "")], timing, in_everything)
                .await?;
        }
        let text = text.trim();
        let shows = |f: &str, wanted: &str| {
            item_list(f).is_some_and(|l| l.filter.eq_ignore_ascii_case(wanted))
        };
        if !item_list(self.current()).is_some_and(|l| l.filter.eq_ignore_ascii_case(text)) {
            if text.is_empty() {
                self.press("Reset search and display everything", timing, |f| {
                    shows(f, "")
                })
                .await?;
            } else {
                let search =
                    button_with_tooltip(self.current(), "Search").ok_or(ModError::NotAvailable)?;
                let fields = [("searchbox", text), (search.as_str(), "")];
                self.client
                    .inventory_form_after(&fields, timing, |f| shows(f, text))
                    .await?;
            }
        }
        if item_list(self.current()).is_some_and(|l| l.page != 1) {
            self.press("First page", timing, |f| {
                item_list(f).is_some_and(|l| l.page == 1)
            })
            .await?;
        }
        Ok(self.current().to_string())
    }

    /// Searches the item browser, over all items, and reads every page: the
    /// items whose name the game finds `text` in, or every item for an empty
    /// `text`.
    pub async fn search_items(
        &mut self,
        text: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<String>, ClientError> {
        let mut form = self.browse(text, timing).await?;
        let mut found = Vec::new();
        loop {
            let list = item_list(&form).ok_or(ModError::NoAnswer)?;
            found.extend(list.items);
            if list.page >= list.pages {
                return Ok(found);
            }
            let next = |f: &str| item_list(f).is_some_and(|l| l.page == list.page + 1);
            form = self.press("Forward one page", timing, next).await?;
        }
    }

    /// Opens the guide on `item`. [`ModError::NoItem`] if the browser does
    /// not list it.
    async fn open(&mut self, item: &str, timing: ReplyTiming) -> Result<GuidePage, ClientError> {
        let mut form = self.browse(item, timing).await?;
        let button = loop {
            if let Some(button) = button_for_item(&form, item) {
                break button;
            }
            let list = item_list(&form).ok_or(ModError::NoAnswer)?;
            if list.page >= list.pages {
                return Err(ModError::NoItem.into());
            }
            let next = |f: &str| item_list(f).is_some_and(|l| l.page == list.page + 1);
            form = self.press("Forward one page", timing, next).await?;
        };
        let about = |f: &str| guide_page(f).is_some_and(|p| p.item == item);
        let form = self
            .client
            .inventory_form_after(&[(&button, "")], timing, about)
            .await?;
        Ok(guide_page(&form).ok_or(ModError::NoAnswer)?)
    }

    /// The guide on `item`, showing its recipes or its usages, at the first.
    async fn guide(
        &mut self,
        item: &str,
        usages: bool,
        timing: ReplyTiming,
    ) -> Result<GuidePage, ClientError> {
        let page = self.open(item, timing).await?;
        if page.shows_usages == usages {
            return Ok(page);
        }
        // pressing the item that is shown turns the page round, and the
        // browser still has it, with the search left as it was
        let button = button_for_item(self.current(), item).ok_or(ModError::NoAnswer)?;
        let turned =
            |f: &str| guide_page(f).is_some_and(|p| p.item == item && p.shows_usages == usages);
        let form = self
            .client
            .inventory_form_after(&[(&button, "")], timing, turned)
            .await?;
        Ok(guide_page(&form).ok_or(ModError::NoAnswer)?)
    }

    /// Every recipe, or every usage, of `item`, in the game's order.
    async fn all_of(
        &mut self,
        item: &str,
        usages: bool,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        let mut page = self.guide(item, usages, timing).await?;
        let next = if usages {
            "Show next usage"
        } else {
            "Show next recipe"
        };
        let mut found = Vec::new();
        for shown in 1..=page.alternates {
            found.extend(page.recipe.clone());
            if shown == page.alternates {
                break;
            }
            let moved =
                |f: &str| guide_page(f).is_some_and(|p| p.item == item && p.alternate == shown + 1);
            let form = self.press(next, timing, moved).await?;
            page = guide_page(&form).ok_or(ModError::NoAnswer)?;
        }
        Ok(found)
    }

    /// The ways to make `item`; empty if there are none. Announced as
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

    /// The recipes `item` is an ingredient of.
    pub async fn usages(
        &mut self,
        item: &str,
        timing: ReplyTiming,
    ) -> Result<Vec<Recipe>, ClientError> {
        self.all_of(item, true, timing).await
    }

    /// Reads the recipes of every item: those the browser lists, and any
    /// further item a recipe takes or makes. Items for which `skip` says so
    /// are left out, such as those already known. An item without a recipe is
    /// in the result with an empty list.
    ///
    /// This is a few round trips per item and one more for each recipe (an
    /// item may have dozens), so it takes a while. Each item is announced as
    /// it is read ([`Event::RecipesRead`]), so an observer such as a recorder
    /// keeps what was read even if it stops early.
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
                // an item the browser does not list has no recipe to read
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

    const ESC: char = '\x1b';

    fn t(text: &str) -> String {
        format!("{ESC}(T@sbz_ui){text}{ESC}E")
    }

    /// "Page: 1 of 8", the numbers being arguments.
    fn page_label(page: usize, pages: usize) -> String {
        format!(
            "{ESC}(T@sbz_ui)Page{ESC}E: {ESC}(T@sbz_ui){ESC}F{page}{ESC}E of {ESC}F{pages}{ESC}E{ESC}E"
        )
    }

    fn tooltip(name: &str, text: &str) -> String {
        format!("tooltip[{name};{text};#32333899;#fff]")
    }

    /// The browser on the right of a page, as the game draws it: the
    /// categories, a filter if one is set, the page, the items and the
    /// buttons to move about.
    fn browser(filter: &str, items: &[&str], page: usize, pages: usize) -> String {
        let mut form = String::from(
            "container[10.5,0]container[0.1,0.1]container[0,0]\
             label[0,0.375;Category:]container_end[]\
             container[0,0.85]\
             item_image_button[0.075,0.075;0.6,0.6;sbz_resources:core_dust;category_most;]\
             item_image_button[0.85,0;0.75,0.75;sbz_power:manual_crafter;category_reciped;]\
             container_end[]container_end[]",
        );
        form += "container[0.1,1.9]container[0,0]";
        if !filter.is_empty() {
            form += &format!("label[3.97,0.2;{}: {filter}]", t("Filter"));
        }
        form += &format!(
            "label[0,0.2;{}]container_end[]container[0,0.5]",
            page_label(page, pages)
        );
        for (i, item) in items.iter().enumerate() {
            let x = 0.85 * (i % 8) as f32;
            let y = 0.85 * (i / 8) as f32;
            form += &format!("item_image_button[{x},{y};0.75,0.75;{item};_#a{i};]");
        }
        form += "container_end[]container_end[]container_end[]";
        form += &format!(
            "field[0,0;3.3,0.75;searchbox;;{filter}]\
             image_button[3.4,0;0.75,0.75;ui_search_icon.png;_#b7;]{}\
             image_button[1.7,0;0.75,0.75;ui_dir_icon.png;_#bb;]{}",
            tooltip("_#b7", &t("Search")),
            tooltip("_#bb", &t("Forward one page")),
        );
        form
    }

    /// A cell of a recipe's grid, in a container of its own as the game
    /// makes them: its place, what it shows and its name.
    fn cell(x: f32, y: f32, item: &str, name: &str, label: &str) -> String {
        format!("container[{x},{y}]item_image_button[0,0;1,1;{item};{name};{label}]container_end[]")
    }

    /// The guide: a title, the grid, an arrow with the type of the craft on
    /// it, the results, and the text about the item.
    fn guide(
        heading: &str,
        item: &str,
        kind: &str,
        cells: &str,
        output: &str,
        nav: &str,
    ) -> String {
        format!(
            "formspec_version[7]size[18,12.35]container[0.3,0.3]\
             label[0,0.2;{title}]container[0,0.6]container[0,1.1]{cells}container_end[]\
             container[3.45,1.05]image[0,0;1.1,1.1;ui_crafting_arrow.png]\
             image_button[0.3,0.3;0.5,0.5;icon.png;_#118;]{kind}container_end[]\
             container[4.8,1.1]{output}container_end[]\
             container_end[]{nav}\
             container[0.1,4.8]textarea[0,0;9.9,5.9;;;{heading}: Some Item\n\nID: {item}\nMod: some]\
             container_end[]container_end[]{browser}",
            title = t("Crafting Guide"),
            browser = browser("", &[item], 1, 1),
        )
    }

    /// The label of the alternates and the buttons around it.
    fn alternates(at: usize, of: usize) -> String {
        format!(
            "container[3.35,4]image_button[0,0;0.5,0.5;ui_skip_icon.png;_#11a;]{}\
             image_button[1.15,0.05;1.2,0.4;blank.png;_#;{at}/{of};;false]\
             image_button[2.35,0;0.5,0.5;ui_dir_icon.png;_#11c;]{}container_end[]",
            tooltip("_#11a", &t("Show first recipe")),
            tooltip("_#11c", &t("Show next recipe")),
        )
    }

    fn compressing() -> String {
        guide(
            &t("Result"),
            "sbz_resources:stone",
            &tooltip("_#118", &t("Compressing")),
            &cell(2.2, 0.0, "sbz_resources:rock 8", "_#117", ""),
            &cell(0.0, 0.0, "sbz_resources:stone", "_#119", ""),
            &alternates(1, 57),
        )
    }

    #[test]
    fn the_item_browser_is_read_but_not_the_pages_own_items() {
        let form = browser("stone", &["default:stone", "sbz_resources:stone"], 1, 2);
        assert_eq!(
            item_list(&form),
            Some(ItemList {
                filter: "stone".into(),
                items: vec!["default:stone".into(), "sbz_resources:stone".into()],
                page: 1,
                pages: 2
            })
        );
        // with no filter, on a page that is not the first
        let read = item_list(&browser("", &["a:b"], 3, 8)).unwrap();
        assert_eq!((read.filter.as_str(), read.page, read.pages), ("", 3, 8));
        // on the guide, the items in the grid are not the list's
        let read = item_list(&compressing()).unwrap();
        assert_eq!(read.items, vec!["sbz_resources:stone".to_string()]);
        assert_eq!(
            item_list("size[8,9]list[current_player;main;0,0;8,4;]"),
            None
        );
        assert_eq!(item_list(""), None);
    }

    #[test]
    fn a_long_filter_is_read_whole_from_the_search_box_where_the_label_cuts_it() {
        let form = browser("no_such_item_zzz", &[], 1, 1)
            .replace("FilterE: no_such_item_zzz", "FilterE: no_suc...");
        assert!(form.contains("no_suc..."));
        let read = item_list(&form).unwrap();
        assert_eq!(read.filter, "no_such_item_zzz");
        assert!(read.items.is_empty());
        // a label that is not cut is what the game applied, whatever is typed
        let form = browser("stone", &[], 1, 1).replace("searchbox;;stone", "searchbox;;ston");
        assert_eq!(item_list(&form).unwrap().filter, "stone");
    }

    #[test]
    fn the_category_that_is_open_is_the_one_drawn_larger() {
        // the fixture's second category is the larger
        let form = browser("", &["a:b"], 1, 1);
        assert_eq!(
            selected_category(&form).as_deref(),
            Some("category_reciped")
        );
        assert_eq!(selected_category("size[8,9]"), None);
    }

    #[test]
    fn buttons_are_found_by_their_tooltip_and_their_item() {
        let form = browser("", &["default:stone"], 1, 1);
        assert_eq!(button_with_tooltip(&form, "Search"), Some("_#b7".into()));
        assert_eq!(
            button_with_tooltip(&form, "Forward one page"),
            Some("_#bb".into())
        );
        assert_eq!(button_with_tooltip(&form, "Last page"), None);
        assert_eq!(button_for_item(&form, "default:stone"), Some("_#a0".into()));
        // a category is not an item of the list
        assert_eq!(button_for_item(&form, "sbz_resources:core_dust"), None);
        assert_eq!(button_for_item(&form, "default:dirt"), None);
    }

    #[test]
    fn a_recipe_is_read_with_the_kind_of_craft_it_is() {
        let page = guide_page(&compressing()).unwrap();
        assert_eq!(page.item, "sbz_resources:stone");
        assert!(!page.shows_usages);
        assert_eq!((page.alternate, page.alternates), (1, 57));
        assert_eq!(
            page.recipe,
            Some(Recipe {
                method: "Compressing".into(),
                output: ("sbz_resources:stone".into(), 1),
                width: 1,
                // eight rock go into the one cell
                ingredients: vec![Some((Ingredient::Item("sbz_resources:rock".into()), 8))],
            })
        );
    }

    #[test]
    fn a_grid_has_empty_cells_and_groups_and_a_stack_for_the_result() {
        let grid = [
            cell(0.0, 0.0, "default:wood", "_#1", "G"),
            cell(1.1, 0.0, "", "_#2", ""),
            // a group cell shows a node of the group, with the count
            cell(2.2, 0.0, "default:wood 3", "_#3", "G"),
            cell(0.0, 1.1, "", "_#4", ""),
            cell(1.1, 1.1, "default:stick", "_#5", ""),
            cell(2.2, 1.1, "", "_#6", ""),
        ]
        .concat();
        let tips = [
            tooltip("_#1", &t("Any item belonging to the wood group")),
            tooltip(
                "_#3",
                &format!(
                    "{ESC}(T@sbz_ui)Any item belonging to the groups {ESC}F{}{ESC}E{ESC}E",
                    "wood and flammable"
                ),
            ),
        ]
        .concat();
        let out = cell(0.0, 0.0, "default:stick 4", "_#7", "");
        let form = guide(&t("Result"), "default:stick", &tips, &grid, &out, "");
        let page = guide_page(&form).unwrap();
        let recipe = page.recipe.unwrap();
        assert_eq!(recipe.output, ("default:stick".into(), 4));
        assert_eq!(recipe.width, 3);
        assert_eq!(
            recipe.ingredients,
            vec![
                Some((Ingredient::Group("wood".into()), 1)),
                None,
                Some((Ingredient::Group("wood,flammable".into()), 3)),
                None,
                Some((Ingredient::Item("default:stick".into()), 1)),
                None,
            ]
        );
        // one alternate has no label for them: it is the first of one
        assert_eq!((page.alternate, page.alternates), (1, 1));
    }

    #[test]
    fn what_an_item_is_used_in_is_told_from_the_heading() {
        let form = guide(
            &t("Ingredient"),
            "sbz_resources:rock",
            "",
            &cell(2.2, 0.0, "sbz_resources:rock 8", "_#117", ""),
            &cell(0.0, 0.0, "sbz_resources:stone", "_#119", ""),
            &alternates(2, 3),
        );
        let page = guide_page(&form).unwrap();
        assert!(page.shows_usages);
        assert_eq!((page.alternate, page.alternates), (2, 3));
        // with no tooltip on the arrow it is a plain craft
        assert_eq!(page.recipe.unwrap().method, "Crafting");
    }

    /// A page with nothing to show, as the game draws it: the word for that
    /// is on a button, as text in a fixed-width type is, and the item itself
    /// is on the side of the arrow it would be on.
    fn empty_page(heading: &str, words: &str, item_side: &str) -> String {
        let none = format!(
            "container[0,0.8]image[0.55,0;1,1;ui_no.png]             image_button[0,1.2;2.1,0.4;blank.png;_#;{};;false]             image_button[0,1.2;2.1,0.4;blank.png;_#;;;false]container_end[]",
            t(words)
        );
        let item = cell(0.0, 0.0, "sbz_abyss:abyssal_rift", "_#87", "");
        let (left, right) = if item_side == "left" {
            (item, none)
        } else {
            (none, item)
        };
        guide(&t(heading), "sbz_abyss:abyssal_rift", "", &left, &right, "")
            .replace("image_button[0.3,0.3;0.5,0.5;icon.png;_#118;]", "")
    }

    #[test]
    fn a_page_with_nothing_to_show_says_so() {
        for form in [
            empty_page("Result", "No recipes", "right"),
            empty_page("Ingredient", "No usages", "left"),
        ] {
            let page = guide_page(&form).unwrap();
            assert_eq!((page.alternate, page.alternates), (0, 0), "{form}");
            assert_eq!(page.recipe, None);
        }
    }

    #[test]
    fn other_forms_are_not_a_guide_page() {
        assert_eq!(guide_page(""), None);
        assert_eq!(guide_page(&browser("", &["a:b"], 1, 1)), None);
        // the guide before an item is chosen has the title and the browser
        let title = format!("label[0,0.2;{}]", t("Crafting Guide"));
        assert_eq!(
            guide_page(&format!("{title}{}", browser("", &["a:b"], 1, 1))),
            None
        );
    }
}
