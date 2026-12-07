//! Liquids: a TA4 water inlet at the sea, a pump and a tank.
//!
//! A water inlet gives water from the sea to a pipe above it, but only at
//! sea level (y 1 or lower) over natural water: its infotext says
//! `Operational`, or what is wrong. A pump (started with a right click, it
//! takes no power) moves liquid through pipes the way it faces. A tank
//! holds 1000 (TA3), 2000 (TA4) units, and its form, which techage only
//! keeps up to date while a player has it open ([`Techage::watch`]), shows
//! what it holds.
//!
//! [`water_line`] plans an inlet, a pipe, a pump, a pipe and a tank in a row
//! along -x over a floor at the sea.

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{field, flatten, plain, read_in};
use super::Techage;
use super::ta2_power::PUMP;
use super::ta4_storage::PIPE;
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::session::AuthProvider;

/// The TA4 water inlet.
pub const WATER_INLET: &str = "techage:ta4_waterinlet";

/// The TA3 tank.
pub const TANK_TA3: &str = "techage:ta3_tank";

/// The TA4 tank.
pub const TANK_TA4: &str = "techage:ta4_tank";

/// What a water inlet says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaterInlet {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it gives water: its infotext says `Operational`.
    pub working: bool,
    /// Its infotext: `Operational`, or what is wrong, such as `Error: Not on
    /// sea level!`.
    pub status: String,
}

/// The water inlet at `pos`, a node named `name` with `metadata`.
pub fn water_inlet(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<WaterInlet> {
    (name == WATER_INLET).then(|| {
        let status = plain(field(metadata, "infotext").unwrap_or(""));
        WaterInlet {
            pos,
            working: status == "Operational",
            status,
        }
    })
}

/// A tank, as its form shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tank {
    /// Where it is.
    pub pos: V3s16,
    /// The most it holds.
    pub capacity: u32,
    /// What it holds: the liquid's item name (such as `techage:water`) and
    /// how much. `None` if it is empty.
    pub liquid: Option<(String, u32)>,
}

impl Tank {
    /// How much it holds.
    pub fn amount(&self) -> u32 {
        self.liquid.as_ref().map_or(0, |(_, n)| *n)
    }
}

/// The tank at `pos`, a node named `name` with `metadata`. `None` until it
/// has a form.
pub fn tank(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Tank> {
    let capacity = match name {
        TANK_TA3 => 1000,
        TANK_TA4 => 2000,
        _ => return None,
    };
    let spec = Formspec::parse(field(metadata, "formspec")?);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    // an empty tank shows `techage:liquid`, one with water `techage:water <n>`
    let liquid = elements.iter().find_map(|e| match e {
        Element::ItemImage { item, .. } => {
            let (name, amount) = item.split_once(' ')?;
            Some((name.to_string(), amount.trim().parse().ok()?))
        }
        _ => None,
    });
    Some(Tank {
        pos,
        capacity,
        liquid,
    })
}

/// A water line to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaterPlan {
    /// Where the inlet goes.
    pub inlet: V3s16,
    /// Where the pump goes.
    pub pump: V3s16,
    /// Where the tank goes.
    pub tank: V3s16,
    /// In order: the inlet, a pipe over it, the pump, a pipe, the tank.
    pub build: Vec<Step>,
}

/// The plan of a water line from the inlet at `inlet`, which has water
/// below it: a pipe over it, then along -x the pump (pumping toward -x), a
/// pipe and the tank, all at the height of the pipe.
pub fn water_line(inlet: V3s16) -> WaterPlan {
    let at = |dx: i16, dy: i16| V3s16 {
        x: inlet.x + dx,
        y: inlet.y + dy,
        ..inlet
    };
    WaterPlan {
        inlet,
        pump: at(-1, 1),
        tank: at(-3, 1),
        build: vec![
            Step::new(inlet, WATER_INLET),
            Step::new(at(0, 1), PIPE),
            Step::new(at(-1, 1), PUMP).facing(Facing::MinusZ),
            Step::new(at(-2, 1), PIPE),
            Step::new(at(-3, 1), TANK_TA4),
        ],
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The water inlet at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn water_inlet(&self, pos: V3s16) -> Option<WaterInlet> {
        read_in(self.client.session(), pos, water_inlet)
    }

    /// The tank at `pos`. `None` if the client has none there, or it has no
    /// form yet.
    #[must_use]
    pub fn tank(&self, pos: V3s16) -> Option<Tank> {
        read_in(self.client.session(), pos, tank)
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_water_line(&mut self, plan: &WaterPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: V3s16 = V3s16 { x: 10, y: 1, z: 3 };

    fn metadata(field: &str, value: &str) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert(field.into(), value.as_bytes().to_vec());
        metadata
    }

    #[test]
    fn an_inlet_says_whether_it_works() {
        let ok = water_inlet(AT, WATER_INLET, &metadata("infotext", "Operational")).unwrap();
        assert!(ok.working);
        let bad = water_inlet(
            AT,
            WATER_INLET,
            &metadata("infotext", "Error: Not on sea level!"),
        )
        .unwrap();
        assert!(!bad.working);
        assert_eq!(bad.status, "Error: Not on sea level!");
        assert!(water_inlet(AT, TANK_TA4, &metadata("infotext", "")).is_none());
    }

    #[test]
    fn a_tank_is_read_from_its_form() {
        let form = |item: &str| {
            metadata(
                "formspec",
                &format!("size[8,3.5]label[0.2,-0.1;Tank]item_image[3.5,1;1,1;{item}]"),
            )
        };
        let full = tank(AT, TANK_TA4, &form("techage:water 42")).unwrap();
        assert_eq!((full.capacity, full.amount()), (2000, 42));
        assert_eq!(full.liquid.unwrap().0, "techage:water");
        let empty = tank(AT, TANK_TA3, &form("techage:liquid")).unwrap();
        assert_eq!(
            (empty.capacity, empty.amount(), empty.liquid),
            (1000, 0, None)
        );
        assert!(tank(AT, PUMP, &form("techage:liquid")).is_none());
    }

    #[test]
    fn a_water_line_runs_from_the_inlet_along_minus_x() {
        let plan = water_line(AT);
        assert_eq!(plan.pump, V3s16 { x: 9, y: 2, ..AT });
        assert_eq!(plan.tank, V3s16 { x: 7, y: 2, ..AT });
        let items: Vec<&str> = plan.build.iter().map(|s| s.item.as_str()).collect();
        assert_eq!(items, [WATER_INLET, PIPE, PUMP, PIPE, TANK_TA4]);
    }
}
