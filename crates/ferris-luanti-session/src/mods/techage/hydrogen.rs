//! TA4 hydrogen: an electrolyzer turns electricity into hydrogen, a fuel
//! cell turns it back, and a pump moves it between them through pipes.
//!
//! The electrolyzer takes power on its left (up to 35 ku, starting once it
//! has been started with its form's button and the grid has charge to
//! spare) and holds up to 200 hydrogen, which it gives on its right. The
//! fuel cell takes hydrogen on its left and gives up to 34 ku on its right.
//! A pump (started with a right click) between them, with a pipe on each
//! side, moves the hydrogen the way it faces.
//!
//! [`hydrogen_line`] plans an electrolyzer, a pump, a fuel cell and a lamp
//! in a row beyond the end of a grid.

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{field, flatten, read_in};
use super::ta2_power::{CABLE, LAMP, PUMP};
use super::ta4_storage::PIPE;
use super::{Power, Techage, bar_power, bars};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::session::AuthProvider;

/// The electrolyzer, a machine with a start/stop button.
pub const ELECTROLYZER: &str = "techage:ta4_electrolyzer";

/// The electrolyzer while it works.
pub const ELECTROLYZER_ON: &str = "techage:ta4_electrolyzer_on";

/// The fuel cell, a machine with a start/stop button.
pub const FUEL_CELL: &str = "techage:ta4_fuelcell";

/// The fuel cell while it works.
pub const FUEL_CELL_ON: &str = "techage:ta4_fuelcell_on";

/// What an electrolyzer's or fuel cell's form shows. Techage only keeps it
/// up to date while a player has it open ([`Techage::watch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HydrogenTank {
    /// Where it is.
    pub pos: V3s16,
    /// The electricity it takes (an electrolyzer) or gives (a fuel cell),
    /// and the most it can.
    pub power: Power,
    /// The hydrogen it holds.
    pub hydrogen: u32,
}

/// The electrolyzer or fuel cell at `pos`, a node named `name` with
/// `metadata`. `None` until it has a form.
pub fn hydrogen_tank(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<HydrogenTank> {
    if ![ELECTROLYZER, ELECTROLYZER_ON, FUEL_CELL, FUEL_CELL_ON].contains(&name) {
        return None;
    }
    let spec = Formspec::parse(field(metadata, "formspec")?);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    // an empty tank shows `techage:liquid`, one with hydrogen shows `techage:hydrogen <n>`
    let hydrogen = elements.iter().find_map(|e| match e {
        Element::ItemImage { item, .. } => item
            .strip_prefix("techage:hydrogen ")
            .and_then(|n| n.trim().parse().ok()),
        _ => None,
    });
    Some(HydrogenTank {
        pos,
        power: bar_power(&bars(&spec.elements), "Electricity")?,
        hydrogen: hydrogen.unwrap_or(0),
    })
}

/// A hydrogen line to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydrogenPlan {
    /// Where the electrolyzer goes.
    pub electrolyzer: V3s16,
    /// Where the pump goes.
    pub pump: V3s16,
    /// Where the fuel cell goes.
    pub fuel_cell: V3s16,
    /// Where the lamp goes.
    pub lamp: V3s16,
    /// In order: the electrolyzer, a pipe, the pump, a pipe, the fuel cell,
    /// a cable and the lamp.
    pub build: Vec<Step>,
}

/// The plan of a hydrogen line beyond `end`, the last node of a line of
/// cable on the floor along +x: the electrolyzer next to it, then a pipe,
/// the pump (which pumps toward +x), a pipe, the fuel cell, a cable and a
/// lamp.
pub fn hydrogen_line(end: V3s16) -> HydrogenPlan {
    let at = |dx: i16| V3s16 {
        x: end.x + dx,
        ..end
    };
    HydrogenPlan {
        electrolyzer: at(1),
        pump: at(3),
        fuel_cell: at(5),
        lamp: at(7),
        build: vec![
            Step::new(at(1), ELECTROLYZER).facing(Facing::PlusZ),
            Step::new(at(2), PIPE),
            Step::new(at(3), PUMP).facing(Facing::PlusZ),
            Step::new(at(4), PIPE),
            Step::new(at(5), FUEL_CELL).facing(Facing::PlusZ),
            Step::new(at(6), CABLE),
            Step::new(at(7), LAMP),
        ],
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The electrolyzer or fuel cell at `pos`. `None` if the client has
    /// none there, or it has no form yet.
    #[must_use]
    pub fn hydrogen_tank(&self, pos: V3s16) -> Option<HydrogenTank> {
        read_in(self.client.session(), pos, hydrogen_tank)
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_hydrogen_line(&mut self, plan: &HydrogenPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn form(label: &str, hydrogen: &str) -> NodeMetadata {
        let text = format!(
            "size[6,4]box[0,-0.1;5.8,0.5;#c6e8ff]label[0.2,-0.1;{label}]\
             container[0.1,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Electricity]\
             label[0.7,0.4;35 ku]image[0,0.5;1,3;x.png]label[0.7,1.5;12 ku]container_end[]\
             item_image[4.5,2;1,1;{hydrogen}]"
        );
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert("formspec".into(), text.as_bytes().to_vec());
        metadata
    }

    #[test]
    fn a_tank_is_read_from_its_form() {
        let full = hydrogen_tank(
            AT,
            ELECTROLYZER,
            &form("Electrolyzer", "techage:hydrogen 7"),
        );
        let full = full.unwrap();
        assert_eq!(
            (full.power, full.hydrogen),
            (
                Power {
                    current: 12,
                    max: 35
                },
                7
            )
        );
        let empty = hydrogen_tank(AT, FUEL_CELL, &form("Fuel Cell", "techage:liquid")).unwrap();
        assert_eq!(empty.hydrogen, 0);
        assert!(hydrogen_tank(AT, PUMP, &form("Pump", "techage:liquid")).is_none());
    }

    #[test]
    fn a_hydrogen_line_goes_from_the_grid_to_a_lamp() {
        let plan = hydrogen_line(AT);
        assert_eq!(plan.electrolyzer, V3s16 { x: AT.x + 1, ..AT });
        assert_eq!(plan.pump, V3s16 { x: AT.x + 3, ..AT });
        assert_eq!(plan.fuel_cell, V3s16 { x: AT.x + 5, ..AT });
        assert_eq!(plan.lamp, V3s16 { x: AT.x + 7, ..AT });
        // a pipe between each tank and the pump
        let items: Vec<&str> = plan.build.iter().map(|s| s.item.as_str()).collect();
        assert_eq!(
            items,
            [ELECTROLYZER, PIPE, PUMP, PIPE, FUEL_CELL, CABLE, LAMP]
        );
    }
}
