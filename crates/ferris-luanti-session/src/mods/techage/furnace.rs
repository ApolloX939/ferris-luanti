//! The TA4 furnace heater and the industrial furnace it heats.
//!
//! A heater takes 14 ku of electricity (on any side but its right) and
//! heats the industrial furnace top right above it. It starts when the
//! furnace top is started, and shows its `_on` node while it has power. A furnace top (TA3) holds up to 4 stacks in `src`,
//! cooks them in the way of an ordinary furnace (and a few recipes only it
//! knows) into `dst`, and is started with its form's button like other
//! machines. It stops for lack of power at the heater with `no fuel or no
//! power`.
//!
//! The furnace cooks what its recipe menu shows: of what is in `src` it may
//! make several things, and `Outp: 1/2` says which of 2 it makes. The
//! menu is only filled in once a player has pressed one of its buttons
//! ([`Techage::choose_furnace_output`]).
//!
//! [`furnace_on_grid`] plans a heater beyond the end of a grid, and the
//! furnace top over it.

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, field, flatten, plain, read_in};
use super::Techage;
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::command::ReplyTiming;
use crate::session::AuthProvider;

/// The furnace heater, without power.
pub const HEATER: &str = "techage:furnace_heater";

/// The furnace heater while it has power.
pub const HEATER_ON: &str = "techage:furnace_heater_on";

/// The industrial furnace top.
pub const FURNACE_TOP: &str = "techage:ta3_furnace_pas";

/// The industrial furnace top while it works.
pub const FURNACE_TOP_ON: &str = "techage:ta3_furnace_act";

/// A furnace heater, as the client sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heater {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it has power and heats.
    pub heating: bool,
}

/// The heater at `pos`, a node named `name`.
pub fn heater(
    pos: V3s16,
    name: &str,
    _metadata: &ferris_luanti_proto::nodemeta::NodeMetadata,
) -> Option<Heater> {
    match name {
        HEATER => Some(false),
        HEATER_ON => Some(true),
        _ => None,
    }
    .map(|heating| Heater { pos, heating })
}

/// What a furnace top's recipe menu shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FurnaceOutput {
    /// Where the furnace top is.
    pub pos: V3s16,
    /// Which of the recipes it shows, from 1.
    pub index: u32,
    /// How many recipes the furnace has for what is in `src`.
    pub count: u32,
    /// What the shown recipe makes. `None` if there is none.
    pub output: Option<String>,
}

/// The recipe menu of the furnace top at `pos`, a node named `name` with
/// `metadata`. `None` until it has a form.
pub fn furnace_output(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<FurnaceOutput> {
    if name != FURNACE_TOP && name != FURNACE_TOP_ON {
        return None;
    }
    let spec = Formspec::parse(field(metadata, "formspec")?);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    // `Outp: <index>/<count>`
    let (index, count) = elements.iter().find_map(|e| match e {
        Element::Label { text, .. } => {
            let text = plain(text);
            let (index, count) = text.strip_prefix("Outp: ")?.split_once('/')?;
            Some((index.trim().parse().ok()?, count.trim().parse().ok()?))
        }
        _ => None,
    })?;
    let output = elements.iter().find_map(|e| match e {
        Element::ItemImageButton { item, name, .. } if name == "b1" && !item.is_empty() => {
            Some(item.clone())
        }
        _ => None,
    });
    Some(FurnaceOutput {
        pos,
        index,
        count,
        output,
    })
}

/// A furnace to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FurnacePlan {
    /// Where the heater goes.
    pub heater: V3s16,
    /// Where the furnace top goes.
    pub top: V3s16,
    /// In order: the heater, and the furnace top over it.
    pub build: Vec<Step>,
}

/// The plan of a heater next to `end`, the last node of a line of cable
/// along +x, and the furnace top on the heater.
pub fn furnace_on_grid(end: V3s16) -> FurnacePlan {
    let heater = V3s16 {
        x: end.x + 1,
        ..end
    };
    let top = V3s16 {
        y: heater.y + 1,
        ..heater
    };
    FurnacePlan {
        heater,
        top,
        build: vec![
            Step::new(heater, HEATER).facing(Facing::PlusX),
            Step::new(top, FURNACE_TOP),
        ],
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The furnace heater at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn heater(&self, pos: V3s16) -> Option<Heater> {
        read_in(self.client.session(), pos, heater)
    }

    /// The recipe menu of the furnace top at `pos`. `None` if the client has
    /// none there, or it has no form yet.
    #[must_use]
    pub fn furnace_output(&self, pos: V3s16) -> Option<FurnaceOutput> {
        read_in(self.client.session(), pos, furnace_output)
    }

    /// Makes the furnace top at `pos` cook `item`, by pressing the menu's
    /// buttons until it shows it, as a player does; what is in its `src`
    /// must make it. Returns the menu. [`ModError::NotAvailable`] if the
    /// client has no furnace top there; [`ModError::NoItem`] if no recipe
    /// makes `item`.
    pub async fn choose_furnace_output(
        &mut self,
        pos: V3s16,
        item: &str,
    ) -> Result<FurnaceOutput, ClientError> {
        self.furnace_output(pos).ok_or(ModError::NotAvailable)?;
        // the first press fills the menu in, and shows the first recipe
        self.press(pos, "priv").await?;
        let limit = ReplyTiming::default().limit;
        self.client
            .wait_until(limit, |s| {
                read_in(s, pos, furnace_output).is_some_and(|m| m.output.is_some())
            })
            .await
            .map_err(|_| ModError::NoItem)?;
        for _ in 0..16 {
            let menu = self.furnace_output(pos).ok_or(ModError::NotAvailable)?;
            if menu.output.as_deref() == Some(item) {
                return Ok(menu);
            }
            if menu.index >= menu.count {
                break;
            }
            self.press(pos, "next").await?;
            self.client
                .wait_until(limit, |s| {
                    read_in(s, pos, furnace_output).is_some_and(|m| m.index > menu.index)
                })
                .await?;
        }
        Err(ModError::NoItem.into())
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_furnace(&mut self, plan: &FurnacePlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::super::ta2_power::CABLE;
    use super::*;
    use ferris_luanti_proto::nodemeta::NodeMetadata;

    const AT: V3s16 = V3s16 { x: 4, y: 2, z: 1 };

    #[test]
    fn a_heater_is_on_or_off_by_its_name() {
        let meta = NodeMetadata::default();
        assert_eq!(heater(AT, HEATER, &meta).map(|h| h.heating), Some(false));
        assert_eq!(heater(AT, HEATER_ON, &meta).map(|h| h.heating), Some(true));
        assert!(heater(AT, CABLE, &meta).is_none());
    }

    #[test]
    fn a_furnaces_recipe_menu_is_read_from_its_form() {
        let mut meta = NodeMetadata::default();
        meta.fields.insert(
            "formspec".into(),
            b"size[8,7.2]label[6,0;Outp: 2/3]item_image_button[6.5,0.5;1,1;default:obsidian;b1;]"
                .to_vec(),
        );
        let menu = furnace_output(AT, FURNACE_TOP, &meta).unwrap();
        assert_eq!(
            (menu.index, menu.count, menu.output.as_deref()),
            (2, 3, Some("default:obsidian"))
        );
        assert!(furnace_output(AT, HEATER, &meta).is_none());
    }

    #[test]
    fn the_top_is_over_the_heater() {
        let plan = furnace_on_grid(AT);
        assert_eq!(plan.heater, V3s16 { x: 5, ..AT });
        assert_eq!(plan.top, V3s16 { x: 5, y: 3, ..AT });
        assert_eq!(plan.build.len(), 2);
    }
}
