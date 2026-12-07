//! TA4's thermal energy storage, which replaces the accu box: a 5 by 5 by 5
//! cube of concrete blocks filled with 27 gravel (22.5 kud), with a pipe
//! inlet in the middle of two opposite walls, joined by pipes to a stack of
//! three heat exchangers, a turbine on their right, and a generator beside
//! the turbine. The exchanger takes power from the grid to heat the gravel,
//! and the generator gives it back. Both are on one grid by cable.
//!
//! The exchanger's bottom block gives the cable, its top the second pipe;
//! its middle block has the form with the start/stop button, which checks
//! the shell (96 concrete blocks, the two inlets, 27 gravel) and the
//! pipes. The pipes are TA3's; the yellow TA4 pipe is the same node.
//!
//! [`thermal_storage`] plans the whole of it with the cube's middle at the
//! given place.

use ferris_luanti_proto::formspec::Formspec;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{field, read_in};
use super::ta2_power::CABLE;
use super::ta3_power::Storage;
use super::{Techage, bars, storage_in};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::session::AuthProvider;

/// A shell block.
pub const CONCRETE: &str = "basic_materials:concrete_block";

/// The filling.
pub const GRAVEL: &str = "default:gravel";

/// The inlet in the middle of a wall, with its pipe on the front and back.
pub const INLET: &str = "techage:ta4_pipe_inlet";

/// A pipe (the TA4 pipe is this node by another name).
pub const PIPE: &str = "techage:ta3_pipeS";

/// The bottom heat exchanger block, which takes the cable and the pipe to
/// the turbine's left.
pub const EXCHANGER_BOTTOM: &str = "techage:heatexchanger1";

/// The middle block, with the form.
pub const EXCHANGER_MIDDLE: &str = "techage:heatexchanger2";

/// The top block, which takes the second pipe.
pub const EXCHANGER_TOP: &str = "techage:heatexchanger3";

/// The turbine.
pub const TURBINE: &str = "techage:ta4_turbine";

/// The generator.
pub const GENERATOR: &str = "techage:ta4_generator";

/// The exchanger's form: what the storage holds and how it charges.
/// `None` until it has a form.
pub fn exchanger(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Storage> {
    if name != EXCHANGER_MIDDLE {
        return None;
    }
    let bars = bars(&Formspec::parse(field(metadata, "formspec")?).elements);
    let (charging, capacity, percent) = storage_in(&bars)?;
    Some(Storage {
        pos,
        charging,
        capacity,
        percent,
    })
}

/// A thermal storage to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThermalPlan {
    /// The middle of the cube's bottom layer.
    pub origin: V3s16,
    /// Where the exchanger's middle block goes (it has the form).
    pub exchanger: V3s16,
    /// Where the turbine goes.
    pub turbine: V3s16,
    /// Where the generator goes.
    pub generator: V3s16,
    /// The cube but for its +z wall, which stays open to fill it through:
    /// the floor, the other walls (the inlet in the middle of the -z wall)
    /// and the roof, in layers from the bottom.
    pub shell: Vec<Step>,
    /// The gravel, from the back to the front, layer by layer.
    pub fill: Vec<Step>,
    /// The +z wall, with its inlet.
    pub close: Vec<Step>,
    /// In order: the pipe from the -z inlet down to the bottom exchanger,
    /// the exchanger stack and its pipe to the turbine, the turbine and
    /// generator, the pipe from the +z inlet round to the top exchanger and
    /// from it down into the turbine, and the cable between the exchanger
    /// and the generator.
    pub rest: Vec<Step>,
}

/// The plan of a thermal storage whose cube has the middle of its bottom
/// layer at `origin`, on its floor. The exchangers stand 4 to the +x and 3
/// to the -z, with the turbine and generator on beyond them; the whole spans
/// 11 by 8 nodes on the floor, from 2 to the -x of the cube's middle to 8
/// to the +x, and from 4 to the -z to 3 to the +z. Needs 96 concrete blocks,
/// 27 gravel, 2 inlets, 20 pipes, 3 exchanger blocks, a turbine, a
/// generator and 6 cables.
pub fn thermal_storage(origin: V3s16) -> ThermalPlan {
    let at = |dx: i16, dy: i16, dz: i16| V3s16 {
        x: origin.x + dx,
        y: origin.y + dy,
        z: origin.z + dz,
    };
    let mut shell = Vec::new();
    let mut close = Vec::new();
    for dy in 0_i16..=4 {
        for dx in -2_i16..=2 {
            for dz in -2_i16..=2 {
                let edge = dx.abs() == 2 || dz.abs() == 2 || dy == 0 || dy == 4;
                if !edge {
                    continue;
                }
                let inlet = dx == 0 && dy == 2 && dz.abs() == 2;
                // an inlet faces along the pipe, either way; the player
                // places each from outside the wall, looking at it
                let step = if inlet {
                    let facing = if dz < 0 {
                        Facing::PlusZ
                    } else {
                        Facing::MinusZ
                    };
                    Step::new(at(dx, dy, dz), INLET).facing(facing)
                } else {
                    Step::new(at(dx, dy, dz), CONCRETE)
                };
                if dz == 2 {
                    close.push(step);
                } else {
                    shell.push(step);
                }
            }
        }
    }
    let mut fill = Vec::new();
    for dy in 1..=3 {
        for dz in -1..=1 {
            for dx in -1..=1 {
                fill.push(Step::new(at(dx, dy, dz), GRAVEL));
            }
        }
    }
    let pipe = |dx: i16, dy: i16, dz: i16| Step::new(at(dx, dy, dz), PIPE);
    let mut rest = vec![
        // from the -z inlet, down the wall and along the floor
        pipe(0, 2, -3),
        pipe(0, 1, -3),
        pipe(0, 0, -3),
        pipe(1, 0, -3),
        pipe(2, 0, -3),
        pipe(3, 0, -3),
        Step::new(at(4, 0, -3), EXCHANGER_BOTTOM).facing(Facing::PlusZ),
        Step::new(at(4, 1, -3), EXCHANGER_MIDDLE).facing(Facing::PlusZ),
        Step::new(at(4, 2, -3), EXCHANGER_TOP).facing(Facing::PlusZ),
        pipe(5, 0, -3),
        Step::new(at(6, 0, -3), TURBINE).facing(Facing::PlusZ),
        Step::new(at(7, 0, -3), GENERATOR).facing(Facing::PlusZ),
    ];
    // from the +z inlet, up and along the east wall to the top exchanger
    rest.extend([pipe(0, 2, 3), pipe(1, 2, 3), pipe(2, 2, 3), pipe(3, 2, 3)]);
    rest.extend((-3..=2).rev().map(|dz| pipe(3, 2, dz)));
    // and from the top exchanger over and down into the turbine
    rest.extend([pipe(5, 2, -3), pipe(6, 2, -3), pipe(6, 1, -3)]);
    // the cable from the exchanger's front to the generator's right
    rest.extend((4..=8).map(|dx| Step::new(at(dx, 0, -4), CABLE)));
    rest.push(Step::new(at(8, 0, -3), CABLE));
    ThermalPlan {
        origin,
        exchanger: at(4, 1, -3),
        turbine: at(6, 0, -3),
        generator: at(7, 0, -3),
        shell,
        fill,
        close,
        rest,
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The thermal storage's exchanger at `pos` (its middle block). `None`
    /// if the client has none there, or it has no form yet.
    #[must_use]
    pub fn exchanger(&self, pos: V3s16) -> Option<Storage> {
        read_in(self.client.session(), pos, exchanger)
    }

    /// Builds `plan` as a player does ([`Client::build`]): the shell, then
    /// the gravel through its open side, then that side, then the rest.
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_thermal_storage(&mut self, plan: &ThermalPlan) -> Result<(), ClientError> {
        self.client.build(&plan.shell, &[]).await?;
        self.client.build(&plan.fill, &[]).await?;
        self.client.build(&plan.close, &[]).await?;
        self.client.build(&plan.rest, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AT: V3s16 = V3s16 { x: 2, y: 20, z: 4 };

    #[test]
    fn a_thermal_storage_has_the_blocks_techage_counts() {
        let plan = thermal_storage(AT);
        let count = |steps: &[Step], item: &str| steps.iter().filter(|s| s.item == item).count();
        let cube: Vec<Step> = plan.shell.iter().chain(&plan.close).cloned().collect();
        assert_eq!(count(&cube, CONCRETE), 96);
        assert_eq!(count(&cube, INLET), 2);
        assert_eq!(count(&plan.fill, GRAVEL), 27);
        assert_eq!(count(&plan.rest, PIPE), 20);
        assert_eq!(count(&plan.rest, CABLE), 6);
        // the inlets are in the middle of opposite walls, 4 apart
        let inlets: Vec<V3s16> = cube
            .iter()
            .filter(|s| s.item == INLET)
            .map(|s| s.at)
            .collect();
        assert!(inlets.iter().all(|p| p.x == AT.x && p.y == AT.y + 2));
        assert_eq!((inlets[0].z - inlets[1].z).abs(), 4);
        // the open side is the +z one, and nothing is placed twice
        assert!(plan.shell.iter().all(|s| s.at.z < AT.z + 2));
        assert!(plan.close.iter().all(|s| s.at.z == AT.z + 2));
        let all: Vec<V3s16> = cube
            .iter()
            .chain(&plan.fill)
            .chain(&plan.rest)
            .map(|s| s.at)
            .collect();
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
        assert_eq!(
            plan.exchanger,
            V3s16 {
                x: AT.x + 4,
                y: AT.y + 1,
                z: AT.z - 3
            }
        );
    }

    #[test]
    fn what_is_placed_has_something_to_be_placed_against() {
        let plan = thermal_storage(AT);
        let mut placed: HashSet<V3s16> = HashSet::new();
        let steps = plan
            .shell
            .iter()
            .chain(&plan.fill)
            .chain(&plan.close)
            .chain(&plan.rest);
        for step in steps {
            let p = step.at;
            let beside = [
                V3s16 { y: p.y - 1, ..p },
                V3s16 { y: p.y + 1, ..p },
                V3s16 { x: p.x - 1, ..p },
                V3s16 { x: p.x + 1, ..p },
                V3s16 { z: p.z - 1, ..p },
                V3s16 { z: p.z + 1, ..p },
            ];
            assert!(
                p.y == AT.y || beside.iter().any(|n| placed.contains(n)),
                "{step:?}"
            );
            placed.insert(p);
        }
    }

    #[test]
    fn an_exchanger_is_read_from_its_form() {
        let form = "size[6.3,4]box[0,-0.1;6.1,0.5;#c6e8ff]label[0.2,-0.1;TA4 Heat Exchanger]\
            container[0.0,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Charging]\
            image[0,0.5;1,3;x.png]label[0.75,1.2;0 ku]container_end[]\
            container[3.8,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Storage]\
            label[0.7,0.4;22 kud]image[0,0.5;1,3;x.png]label[0.7,2.8;0 %]container_end[]";
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert("formspec".into(), form.as_bytes().to_vec());
        let read = exchanger(AT, EXCHANGER_MIDDLE, &metadata).unwrap();
        assert_eq!((read.charging, read.capacity, read.percent), (0, 22, 0));
        assert!(exchanger(AT, EXCHANGER_TOP, &metadata).is_none());
    }
}
