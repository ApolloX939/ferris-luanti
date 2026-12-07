//! TA4 power sources.
//!
//! A solar unit is a carrier with a solar module on its left and its right,
//! each laid so that it faces the carrier (placed by a player looking toward
//! the carrier). Carriers in a row along their front and back join up, and
//! TA4 low-power cables (red) take their direct current to the left of a
//! solar inverter, which gives it as electricity on its right. A pair of
//! modules gives up to 3 ku, by the biome's heat, while the sun is up (6:00
//! to 18:00) and the node above each module has full daylight.
//!
//! A wind turbine is a rotor with its nacelle on its front, on a mast that
//! carries the cable down from the rotor's bottom (techage plasters the
//! cable over with pillar blocks using a trowel; the bare cable works the
//! same). It gives up to 70 ku while there is wind (5:00 to 9:00 and 17:00
//! to 21:00), once started with its form's button, and only out at sea: the
//! mast's 41 by 41 surroundings must be water at y = 1 and mostly air from
//! y = 2 to 22, with no other turbine within 13 nodes.
//!
//! An isolation transformer or an electric meter joins two grids: placed in
//! a line of cable, it passes power between the cable on its left and the
//! one on its right once started with its form's button. A laser does
//! without a cable between: an emitter, placed looking along the line, and
//! a receiver some nodes on, placed looking back at it, with only air
//! between, join their grids by themselves.
//!
//! [`solar_plant`] plans a row of solar units with an inverter and a lamp,
//! [`wind_turbine`] a turbine on a short mast with a lamp, and
//! [`grid_link`] and [`laser_link`] a second grid with a lamp beyond a
//! grid's end.

use ferris_luanti_proto::formspec::Formspec;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{field, read_in};
use super::ta2_power::{CABLE, LAMP};
use super::{Power, Techage, bar_power, bars};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::session::AuthProvider;

/// A solar module, laid beside a carrier.
pub const SOLAR_MODULE: &str = "techage:ta4_solar_module";

/// A solar carrier, 1 node high.
pub const SOLAR_CARRIER: &str = "techage:ta4_solar_carrier";

/// A solar carrier, 2 nodes high (the modules go beside its top).
pub const SOLAR_CARRIER_TALL: &str = "techage:ta4_solar_carrierB";

/// A TA4 low-power cable, for solar power only (it becomes
/// `techage:ta4_power_cableA` where it bends).
pub const LOW_POWER_CABLE: &str = "techage:ta4_power_cableS";

/// A TA4 low-power junction box.
pub const LOW_POWER_BOX: &str = "techage:ta4_power_box";

/// A solar inverter, a machine with a start/stop button: solar power on its
/// left, electricity on its right.
pub const INVERTER: &str = "techage:ta4_solar_inverter";

/// A wind turbine's rotor, a machine with a start/stop button that gives
/// electricity on its bottom.
pub const ROTOR: &str = "techage:ta4_wind_turbine";

/// The nacelle, on the rotor's front.
pub const NACELLE: &str = "techage:ta4_wind_turbine_nacelle";

/// The signal lamp that may go on top of the rotor, for show.
pub const SIGNAL_LAMP: &str = "techage:rotor_signal_lamp_off";

/// An isolation transformer, a machine with a start/stop button, that joins
/// the grids on its left and right.
pub const TRANSFORMER: &str = "techage:ta4_transformer";

/// An electric meter: the same, but it counts what it passes on.
pub const ELECTRIC_METER: &str = "techage:ta4_electricmeter";

/// The laser beam emitter, which sends along the way it is placed looking.
pub const LASER_EMITTER: &str = "techage:ta4_laser_emitter";

/// The laser beam receiver, which takes the beam on the side it is placed
/// looking at.
pub const LASER_RECEIVER: &str = "techage:ta4_laser_receiver";

/// What a solar inverter's form shows. Techage only keeps it up to date
/// while a player has the form open ([`Techage::watch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inverter {
    /// Where it is.
    pub pos: V3s16,
    /// The solar power it has, and the most it takes (100 ku).
    pub dc: Power,
    /// The electricity it gives, and the most it can (the solar power).
    pub ac: Power,
}

/// The solar inverter at `pos`, a node named `name` with `metadata`. `None`
/// until it has a form.
pub fn inverter(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Inverter> {
    if name != INVERTER {
        return None;
    }
    let bars = bars(&Formspec::parse(field(metadata, "formspec")?).elements);
    Some(Inverter {
        pos,
        dc: bar_power(&bars, "Power DC")?,
        ac: bar_power(&bars, "Power AC")?,
    })
}

/// A solar plant to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolarPlan {
    /// Where the carriers go, in their row.
    pub carriers: Vec<V3s16>,
    /// Where the inverter goes.
    pub inverter: V3s16,
    /// Where the lamp goes.
    pub lamp: V3s16,
    /// In order: the carriers (placed from their -x side, so their left is
    /// +z), the modules beside each (each placed from the far side, looking
    /// toward its carrier), low-power cables on from the row, the inverter
    /// (placed from its -z side, so the cables meet its left), a cable and
    /// the lamp.
    pub build: Vec<Step>,
}

/// The plan of a solar plant with its first carrier at `first`, on its
/// floor: `units` carriers in a row along +x with a module at +z and -z of
/// each, then 2 low-power cables, the inverter, an electric cable and a
/// lamp, on along +x.
pub fn solar_plant(first: V3s16, units: u8) -> SolarPlan {
    let at = |dx: i16, dz: i16| V3s16 {
        x: first.x + dx,
        z: first.z + dz,
        ..first
    };
    let units = i16::from(units);
    let carriers: Vec<V3s16> = (0..units).map(|n| at(n, 0)).collect();
    let mut build: Vec<Step> = carriers
        .iter()
        .map(|&c| Step::new(c, SOLAR_CARRIER).facing(Facing::PlusX))
        .collect();
    for n in 0..units {
        build.push(Step::new(at(n, 1), SOLAR_MODULE).facing(Facing::MinusZ));
        build.push(Step::new(at(n, -1), SOLAR_MODULE).facing(Facing::PlusZ));
    }
    build.push(Step::new(at(units, 0), LOW_POWER_CABLE));
    build.push(Step::new(at(units + 1, 0), LOW_POWER_CABLE));
    let inverter = at(units + 2, 0);
    build.push(Step::new(inverter, INVERTER).facing(Facing::PlusZ));
    build.push(Step::new(at(units + 3, 0), CABLE));
    let lamp = at(units + 4, 0);
    build.push(Step::new(lamp, LAMP));
    SolarPlan {
        carriers,
        inverter,
        lamp,
        build,
    }
}

/// A wind turbine to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindPlan {
    /// Where the rotor goes.
    pub rotor: V3s16,
    /// Where the lamp goes.
    pub lamp: V3s16,
    /// In order: the cable up from where the player stands, the rotor on
    /// it (placed from its -z side, so its front is -z), the nacelle on
    /// its front, the signal lamp on its top, then a cable on from the
    /// bottom of the mast and the lamp.
    pub build: Vec<Step>,
}

/// The plan of a wind turbine whose mast stands at `foot`, on the floor
/// there: cables at `foot` and above it, the rotor 2 nodes above `foot`
/// with the nacelle on its -z side and the signal lamp on top, and a cable
/// and a lamp on along +x from `foot`.
pub fn wind_turbine(foot: V3s16) -> WindPlan {
    let at = |dx: i16, dy: i16, dz: i16| V3s16 {
        x: foot.x + dx,
        y: foot.y + dy,
        z: foot.z + dz,
    };
    let rotor = at(0, 2, 0);
    let lamp = at(2, 0, 0);
    let build = vec![
        Step::new(foot, CABLE),
        Step::new(at(0, 1, 0), CABLE),
        Step::new(rotor, ROTOR).facing(Facing::PlusZ),
        Step::new(at(0, 2, -1), NACELLE),
        Step::new(at(0, 3, 0), SIGNAL_LAMP),
        Step::new(at(1, 0, 0), CABLE),
        Step::new(lamp, LAMP),
    ];
    WindPlan { rotor, lamp, build }
}

/// A second grid joined on beyond the end of a first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPlan {
    /// Where the transformer, meter or laser emitter goes.
    pub device: V3s16,
    /// Where the lamp on the far grid goes.
    pub lamp: V3s16,
    /// In order: the device (and for a laser the receiver on, with air
    /// between), the cable after it, and the lamp.
    pub build: Vec<Step>,
}

/// The plan of a grid beyond `end`, the last node of a line of cable on the
/// floor along +x: a transformer or meter (`device`) next to it, a cable and
/// a lamp.
pub fn grid_link(end: V3s16, device: &str) -> LinkPlan {
    let at = |dx: i16| V3s16 {
        x: end.x + dx,
        ..end
    };
    LinkPlan {
        device: at(1),
        lamp: at(3),
        build: vec![
            Step::new(at(1), device).facing(Facing::PlusZ),
            Step::new(at(2), CABLE),
            Step::new(at(3), LAMP),
        ],
    }
}

/// The plan of a grid beyond `end` by laser: the emitter next to it,
/// looking along +x, the receiver `gap` nodes of air on, looking back, a
/// cable and a lamp.
pub fn laser_link(end: V3s16, gap: u8) -> LinkPlan {
    let at = |dx: i16| V3s16 {
        x: end.x + dx,
        ..end
    };
    let gap = i16::from(gap);
    LinkPlan {
        device: at(1),
        lamp: at(gap + 4),
        build: vec![
            Step::new(at(1), LASER_EMITTER).facing(Facing::PlusX),
            Step::new(at(gap + 2), LASER_RECEIVER).facing(Facing::MinusX),
            Step::new(at(gap + 3), CABLE),
            Step::new(at(gap + 4), LAMP),
        ],
    }
}

/// What a transformer's or meter's form shows of the power it moves.
/// `None` until it has a form.
pub fn link_power(_pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Power> {
    if name != TRANSFORMER && name != ELECTRIC_METER {
        return None;
    }
    let bars = bars(&Formspec::parse(field(metadata, "formspec")?).elements);
    bar_power(&bars, "Power")
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The power the transformer or meter at `pos` moves, as its form shows
    /// it. `None` if the client has none there, or it has no form yet.
    #[must_use]
    pub fn link_power(&self, pos: V3s16) -> Option<Power> {
        read_in(self.client.session(), pos, link_power)
    }

    /// The solar inverter at `pos`. `None` if the client has none there, or
    /// it has no form yet.
    #[must_use]
    pub fn inverter(&self, pos: V3s16) -> Option<Inverter> {
        read_in(self.client.session(), pos, inverter)
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_solar_plant(&mut self, plan: &SolarPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_wind_turbine(&mut self, plan: &WindPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AT: V3s16 = V3s16 { x: 4, y: 20, z: 6 };

    #[test]
    fn a_solar_plant_is_planned_in_a_row() {
        let plan = solar_plant(AT, 2);
        let at = |dx: i16, dz: i16| V3s16 {
            x: AT.x + dx,
            z: AT.z + dz,
            ..AT
        };
        assert_eq!(plan.carriers, vec![at(0, 0), at(1, 0)]);
        assert_eq!((plan.inverter, plan.lamp), (at(4, 0), at(6, 0)));
        let steps = &plan.build;
        assert_eq!(
            steps.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            steps.len()
        );
        assert!(steps.iter().all(|s| s.at.y == AT.y));
        // each module faces its carrier
        for step in steps.iter().filter(|s| s.item == SOLAR_MODULE) {
            let expected = if step.at.z > AT.z {
                Facing::MinusZ
            } else {
                Facing::PlusZ
            };
            assert_eq!(step.facing, Some(expected), "{step:?}");
        }
        assert_eq!(steps.iter().filter(|s| s.item == SOLAR_MODULE).count(), 4);
        let inverter = steps.iter().find(|s| s.item == INVERTER).unwrap();
        assert_eq!(inverter.facing, Some(Facing::PlusZ));
        // the carriers come before their modules
        let first_module = steps.iter().position(|s| s.item == SOLAR_MODULE).unwrap();
        assert!(
            steps[..first_module]
                .iter()
                .all(|s| s.item == SOLAR_CARRIER)
        );
    }

    #[test]
    fn a_wind_turbine_is_planned_on_a_short_mast() {
        let plan = wind_turbine(AT);
        assert_eq!(plan.rotor, V3s16 { y: AT.y + 2, ..AT });
        assert_eq!(plan.lamp, V3s16 { x: AT.x + 2, ..AT });
        let steps = &plan.build;
        let index = |item: &str| steps.iter().position(|s| s.item == item).unwrap();
        // the mast's cable is there before the rotor, and the nacelle
        // goes on its front, -z as placed
        assert!(index(ROTOR) > 1);
        assert_eq!(steps[index(ROTOR)].facing, Some(Facing::PlusZ));
        assert_eq!(
            steps[index(NACELLE)].at,
            V3s16 {
                y: AT.y + 2,
                z: AT.z - 1,
                ..AT
            }
        );
        assert_eq!(steps.last().unwrap().item, LAMP);
    }

    #[test]
    fn a_second_grid_is_joined_by_a_device_or_a_laser() {
        let link = grid_link(AT, TRANSFORMER);
        assert_eq!(link.device, V3s16 { x: AT.x + 1, ..AT });
        assert_eq!(link.lamp, V3s16 { x: AT.x + 3, ..AT });
        assert_eq!(link.build.len(), 3);
        let laser = laser_link(AT, 5);
        let at = |dx: i16| V3s16 { x: AT.x + dx, ..AT };
        // the receiver is 5 nodes of air on from the emitter, and looks back
        assert_eq!(laser.build[0].at, at(1));
        assert_eq!(laser.build[1].at, at(7));
        assert_eq!(laser.build[0].facing, Some(Facing::PlusX));
        assert_eq!(laser.build[1].facing, Some(Facing::MinusX));
        assert_eq!(laser.lamp, at(9));
    }

    #[test]
    fn a_transformers_power_is_read_from_its_form() {
        let form = "size[10,6]label[0.2,-0.1;TA4 Isolation Transformer]            container[2.5,0.7]box[0,0;2.3,3.3;#395c74]label[0.2,0;Power]            label[0.7,0.4;100 ku]image[0,0.5;1,3;x.png]label[0.7,2.0;7 ku]container_end[]";
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert("formspec".into(), form.as_bytes().to_vec());
        let read = link_power(AT, TRANSFORMER, &metadata).unwrap();
        assert_eq!(
            read,
            Power {
                current: 7,
                max: 100
            }
        );
        assert!(link_power(AT, INVERTER, &metadata).is_none());
    }

    #[test]
    fn an_inverter_is_read_from_its_form() {
        let form = "size[6,4]box[0,-0.1;5.8,0.5;#c6e8ff]label[2.5,-0.1;Inverter]\
            container[0,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Power DC]\
            label[0.7,0.4;100 ku]image[0,0.5;1,3;x.png]label[0.7,2.7;3 ku]container_end[]\
            container[3.5,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Power AC]\
            label[0.7,0.4;3 ku]image[0,0.5;1,3;x.png]label[0.7,1.2;1 ku]container_end[]\
            image_button[2.5,3;1,1;techage_inv_button_on.png;state_button;]";
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert("formspec".into(), form.as_bytes().to_vec());
        let read = inverter(AT, INVERTER, &metadata).unwrap();
        assert_eq!(
            read.dc,
            Power {
                current: 3,
                max: 100
            }
        );
        assert_eq!(read.ac, Power { current: 1, max: 3 });
        assert!(inverter(AT, SOLAR_CARRIER, &metadata).is_none());
    }
}
