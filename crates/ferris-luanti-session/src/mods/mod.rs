//! Typed access to what mods show in their forms.

pub mod unified_inventory;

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
    /// The grid, row by row; `None` is an empty cell.
    pub ingredients: Vec<Option<Ingredient>>,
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
}

impl std::fmt::Display for ModError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAvailable => "the server's inventory form is not the mod's",
            Self::NoAnswer => "the mod did not answer in time",
            Self::NoRecipe => "there is no recipe",
        })
    }
}

impl std::error::Error for ModError {}
