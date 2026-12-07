//! The autocrafter and the recipe block.
//!
//! An autocrafter (TA3 and TA4) crafts from what is in its `src` list into
//! its `dst` list, to the recipe in its 3 by 3 `recipe` grid; its `output`
//! slot shows what the recipe makes, or is empty if the grid makes nothing.
//! A player sets the recipe by putting an item in each cell the recipe uses:
//! the autocrafter keeps a copy and gives the item back, so one of each
//! will do. A TA4 recipe block holds up to 10 recipes the same way, in its
//! `input` grid, for controllers to hand to autocrafters.

use ferris_luanti_proto::formspec::Element;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, field, flatten, plain, read_in, stacks};
use super::{Slot, Techage};
use crate::client::ClientError;
use crate::session::AuthProvider;

/// The TA3 autocrafter.
pub const AUTOCRAFTER_TA3: &str = "techage:ta3_autocrafter_pas";

/// The TA4 autocrafter.
pub const AUTOCRAFTER_TA4: &str = "techage:ta4_autocrafter_pas";

/// The TA4 recipe block.
pub const RECIPE_BLOCK: &str = "techage:ta4_recipeblock";

/// The cells of a recipe grid, row by row.
pub const GRID: usize = 9;

/// How many recipes a recipe block holds.
pub const RECIPE_BLOCK_RECIPES: u32 = 10;

/// The recipe an autocrafter or recipe block shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// Where the node is.
    pub pos: V3s16,
    /// The 9 cells of the grid, row by row.
    pub grid: Vec<Slot>,
    /// What the grid makes (an item and how many), if it makes anything.
    pub output: Slot,
    /// For a recipe block, which of its recipes it shows, from 1.
    pub number: Option<u32>,
}

/// The recipe of the autocrafter at `pos`, a node named `name` with
/// `metadata`.
pub fn autocrafter(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Recipe> {
    if name != AUTOCRAFTER_TA3 && name != AUTOCRAFTER_TA4 {
        return None;
    }
    Some(recipe_of(pos, metadata, "recipe", None))
}

/// The recipe the recipe block at `pos`, a node named `name` with
/// `metadata`, shows.
pub fn recipe_block(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Recipe> {
    (name == RECIPE_BLOCK).then(|| recipe_of(pos, metadata, "input", Some(number_in(metadata))))
}

fn recipe_of(pos: V3s16, metadata: &NodeMetadata, grid: &str, number: Option<u32>) -> Recipe {
    let mut cells = stacks(metadata, grid);
    cells.resize(GRID, None);
    Recipe {
        pos,
        grid: cells,
        output: stacks(metadata, "output").into_iter().next().flatten(),
        number,
    }
}

/// Which recipe a recipe block's form says it shows: `Recipe: <n>/10`.
fn number_in(metadata: &NodeMetadata) -> u32 {
    let spec =
        ferris_luanti_proto::formspec::Formspec::parse(field(metadata, "formspec").unwrap_or(""));
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    elements
        .into_iter()
        .find_map(|e| match e {
            Element::Label { text, .. } => {
                let text = plain(text);
                let (_, rest) = text.split_once(": ")?;
                rest.split_once('/')?.0.trim().parse().ok()
            }
            _ => None,
        })
        .unwrap_or(1)
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The recipe of the autocrafter at `pos`. `None` if the client has
    /// none there.
    #[must_use]
    pub fn autocrafter(&self, pos: V3s16) -> Option<Recipe> {
        read_in(self.client.session(), pos, autocrafter)
    }

    /// The recipe the recipe block at `pos` shows. `None` if the client has
    /// none there.
    #[must_use]
    pub fn recipe_block(&self, pos: V3s16) -> Option<Recipe> {
        read_in(self.client.session(), pos, recipe_block)
    }

    /// Sets the recipe of the autocrafter at `pos` to `cells`, row by row:
    /// the item for each cell, `None` for an empty cell. The player needs
    /// each item in their main list (one is enough, however many cells use
    /// it) and the autocrafter in reach. Returns the autocrafter's recipe
    /// once every cell is set; its `output` is what the recipe makes.
    /// [`ModError::NotAvailable`] if the client has no autocrafter there;
    /// [`ModError::NoItem`] if the player lacks an item.
    pub async fn set_autocrafter_recipe(
        &mut self,
        pos: V3s16,
        cells: &[Option<&str>],
    ) -> Result<Recipe, ClientError> {
        self.autocrafter(pos).ok_or(ModError::NotAvailable)?;
        self.fill_grid(pos, "recipe", cells).await?;
        self.autocrafter(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Sets the recipe the recipe block at `pos` shows (see
    /// [`set_autocrafter_recipe`](Self::set_autocrafter_recipe)); the block
    /// keeps it as the recipe of its current number.
    pub async fn set_recipe_block(
        &mut self,
        pos: V3s16,
        cells: &[Option<&str>],
    ) -> Result<Recipe, ClientError> {
        self.recipe_block(pos).ok_or(ModError::NotAvailable)?;
        self.fill_grid(pos, "input", cells).await?;
        self.recipe_block(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Shows the recipe block's next recipe (`next` is true) or its
    /// previous one, with its buttons `>>` and `<<`, and waits for the form
    /// to say which. The numbers go round 1 to 10 without wrapping: at an
    /// end the button changes nothing, and the block is returned as it is.
    pub async fn turn_recipe_block(
        &mut self,
        pos: V3s16,
        next: bool,
    ) -> Result<Recipe, ClientError> {
        let before = self.recipe_block(pos).ok_or(ModError::NotAvailable)?;
        let wanted = before
            .number
            .map(|n| if next { n + 1 } else { n.saturating_sub(1) })
            .filter(|n| (1..=RECIPE_BLOCK_RECIPES).contains(n));
        self.press(pos, if next { "next" } else { "priv" }).await?;
        let Some(wanted) = wanted else {
            return self
                .recipe_block(pos)
                .ok_or_else(|| ModError::NoAnswer.into());
        };
        self.client
            .wait_until(crate::command::ReplyTiming::default().limit, |s| {
                read_in(s, pos, recipe_block).is_some_and(|r| r.number == Some(wanted))
            })
            .await?;
        self.recipe_block(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Puts one of each item of `cells` into its cell of `list`.
    async fn fill_grid(
        &mut self,
        pos: V3s16,
        list: &str,
        cells: &[Option<&str>],
    ) -> Result<(), ClientError> {
        if cells.len() > GRID {
            return Err(ModError::NoItem.into());
        }
        for (cell, item) in cells.iter().enumerate() {
            let Some(item) = item else { continue };
            let from = self
                .client
                .session()
                .inventory()
                .list("main")
                .and_then(|l| l.items.iter().position(|s| s.name == *item))
                .ok_or(ModError::NoItem)?;
            let from = u32::try_from(from).map_err(|_| ModError::NoItem)?;
            self.move_in_to(pos, list, from, Some(cell), 1).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn crafter() -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        let mut recipe = vec![ItemStack::default(); 9];
        recipe[0] = ItemStack::new("default:wood", 1);
        recipe[3] = ItemStack::new("default:wood", 1);
        metadata.inventory.set_list(InventoryList {
            name: "recipe".into(),
            width: 0,
            items: recipe,
        });
        metadata.inventory.set_list(InventoryList {
            name: "output".into(),
            width: 0,
            items: vec![ItemStack::new("default:stick", 4)],
        });
        metadata
    }

    #[test]
    fn an_autocrafters_recipe_is_read_cell_by_cell() {
        let recipe = autocrafter(AT, AUTOCRAFTER_TA4, &crafter()).unwrap();
        assert_eq!(recipe.grid.len(), 9);
        assert_eq!(recipe.grid[0], Some(("default:wood".to_string(), 1)));
        assert_eq!(recipe.grid[1], None);
        assert_eq!(recipe.output, Some(("default:stick".to_string(), 4)));
        assert_eq!(recipe.number, None);
        assert!(autocrafter(AT, "default:chest", &crafter()).is_none());
    }

    #[test]
    fn a_recipe_block_says_which_recipe_it_shows() {
        let mut metadata = NodeMetadata::default();
        metadata.fields.insert(
            "formspec".to_string(),
            b"size[8,7.4]label[5.5,0.5;Recipe: 3/10]".to_vec(),
        );
        let recipe = recipe_block(AT, RECIPE_BLOCK, &metadata).unwrap();
        assert_eq!(recipe.number, Some(3));
        assert_eq!(recipe.grid.len(), 9);
        assert_eq!(recipe.output, None);
    }
}
