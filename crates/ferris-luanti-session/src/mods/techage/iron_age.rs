//! TA1, the iron age: charcoal from a pile of wood under dirt.
//!
//! A charcoal pile is a 3×3×3 cube of wood with a lighter at the center of
//! its bottom, all in a 5×5×5 shell of dirt (98 dirt, 26 wood). Lit with
//! flint and steel, the lighter starts burning a second later; the pile must
//! be whole within 10 seconds of that, or it collapses into burning coal.
//! Whole, it smokes for 20 minutes, then its bottom layer of wood has turned
//! to charcoal and the rest of the wood is gone.
//!
//! A player builds it with a hole in one side down to the lighter, lights the
//! lighter through the hole and closes the hole quickly; [`charcoal_pile`]
//! plans it so.

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::number;
use crate::client::build::Step;

/// The lighter, before it is lit.
pub const LIGHTER: &str = "techage:lighter";

/// A lighter that is lit, under a charcoal pile.
pub const LIGHTER_BURN: &str = "techage:lighter_burn";

/// Charcoal, what a pile leaves.
pub const CHARCOAL: &str = "techage:charcoal";

/// What lights a lighter.
pub const FLINT_AND_STEEL: &str = "fire:flint_and_steel";

/// What a pile is covered with.
pub const DIRT: &str = "default:dirt";

/// Where a charcoal pile is in its burning, read at its lighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PileState {
    /// The lighter is not lit.
    Unlit,
    /// The lighter is lit; the pile is not yet found whole, which it must be
    /// within 10 seconds or it collapses. Techage looks every 20 seconds.
    Starting,
    /// The pile is whole and smoking.
    Smoking,
    /// The pile has burned: charcoal is where the lighter was.
    Charcoal,
}

/// The state of the pile whose lighter is (or was) at a node named `name`
/// with `metadata`, or `None` if it is no part of a pile there.
pub fn pile_state(name: &str, metadata: Option<&NodeMetadata>) -> Option<PileState> {
    match name {
        LIGHTER => Some(PileState::Unlit),
        LIGHTER_BURN if metadata.is_some_and(|m| number(m, "running") == 1) => {
            Some(PileState::Smoking)
        }
        LIGHTER_BURN => Some(PileState::Starting),
        CHARCOAL => Some(PileState::Charcoal),
        _ => None,
    }
}

/// A charcoal pile to build, in order: [`build`](Self::build) leaves a hole
/// in its -x side down to the lighter, through which it is lit, and
/// [`close`](Self::close) fills the hole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilePlan {
    /// Where the lighter goes.
    pub lighter: V3s16,
    /// Everything but the hole, a layer at a time from the bottom, each
    /// layer from its center out.
    pub build: Vec<Step>,
    /// The hole: the wood beside the lighter, then the dirt beside that.
    pub close: Vec<Step>,
}

impl PilePlan {
    /// The empty node beside the lighter that lighting it points from.
    pub fn hole(&self) -> V3s16 {
        V3s16 {
            x: self.lighter.x - 1,
            ..self.lighter
        }
    }
}

/// The plan of a charcoal pile with its lighter at `lighter`, of the wood
/// `wood` (any of `group:wood`, such as `default:wood`). It stands on what
/// is below `lighter.y - 1`.
pub fn charcoal_pile(lighter: V3s16, wood: &str) -> PilePlan {
    let at = |dx: i16, dy: i16, dz: i16| V3s16 {
        x: lighter.x + dx,
        y: lighter.y + dy,
        z: lighter.z + dz,
    };
    let hole = [at(-1, 0, 0), at(-2, 0, 0)];
    let mut build = Vec::with_capacity(123);
    for dy in -1..=3 {
        // from the center out, so each node has a placed neighbor
        let mut layer: Vec<(i16, i16)> = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)))
            .collect();
        layer.sort_by_key(|&(dx, dz)| (dx.abs().max(dz.abs()), dx.abs() + dz.abs()));
        for (dx, dz) in layer {
            let pos = at(dx, dy, dz);
            if hole.contains(&pos) {
                continue;
            }
            let inside = (0..=2).contains(&dy) && dx.abs() <= 1 && dz.abs() <= 1;
            let item = match (inside, (dx, dy, dz)) {
                (true, (0, 0, 0)) => LIGHTER,
                (true, _) => wood,
                (false, _) => DIRT,
            };
            build.push(Step::new(pos, item));
        }
    }
    PilePlan {
        lighter,
        build,
        close: vec![Step::new(hole[0], wood), Step::new(hole[1], DIRT)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const LIGHT: V3s16 = V3s16 { x: 10, y: 5, z: -4 };

    fn count(steps: &[Step], item: &str) -> usize {
        steps.iter().filter(|s| s.item == item).count()
    }

    #[test]
    fn a_charcoal_pile_is_planned_whole_with_its_hole_last() {
        let plan = charcoal_pile(LIGHT, "default:wood");
        let all: Vec<Step> = plan.build.iter().chain(&plan.close).cloned().collect();
        assert_eq!(all.len(), 125);
        assert_eq!(
            all.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            125,
            "each place once"
        );
        assert_eq!(count(&all, "default:wood"), 26);
        assert_eq!(count(&all, DIRT), 98);
        assert_eq!(count(&all, LIGHTER), 1);
        assert!(plan.build.contains(&Step::new(LIGHT, LIGHTER)));
        // the wood is the cube above the lighter's layer, around it
        for step in all.iter().filter(|s| s.item == "default:wood") {
            let (dx, dy, dz) = (
                step.at.x - LIGHT.x,
                step.at.y - LIGHT.y,
                step.at.z - LIGHT.z,
            );
            assert!(
                dx.abs() <= 1 && dz.abs() <= 1 && (0..=2).contains(&dy),
                "{step:?}"
            );
        }
        assert_eq!(plan.hole(), V3s16 { x: 9, ..LIGHT });
        assert_eq!(
            plan.close,
            vec![
                Step::new(V3s16 { x: 9, ..LIGHT }, "default:wood"),
                Step::new(V3s16 { x: 8, ..LIGHT }, DIRT),
            ]
        );
    }

    #[test]
    fn each_node_of_a_pile_has_a_neighbor_when_its_turn_comes() {
        let plan = charcoal_pile(LIGHT, "default:wood");
        let mut placed = HashSet::new();
        for step in plan.build.iter().chain(&plan.close) {
            let p = step.at;
            // the bottom layer stands on the ground
            let held = p.y == LIGHT.y - 1
                || [
                    V3s16 { y: p.y - 1, ..p },
                    V3s16 { x: p.x - 1, ..p },
                    V3s16 { x: p.x + 1, ..p },
                    V3s16 { z: p.z - 1, ..p },
                    V3s16 { z: p.z + 1, ..p },
                ]
                .iter()
                .any(|n| placed.contains(n));
            assert!(held, "{step:?}");
            placed.insert(p);
        }
    }

    #[test]
    fn a_pile_is_read_at_its_lighter() {
        let mut running = NodeMetadata::default();
        running.fields.insert("running".to_string(), b"1".to_vec());
        assert_eq!(pile_state(LIGHTER, None), Some(PileState::Unlit));
        assert_eq!(pile_state(LIGHTER_BURN, None), Some(PileState::Starting));
        assert_eq!(
            pile_state(LIGHTER_BURN, Some(&NodeMetadata::default())),
            Some(PileState::Starting)
        );
        assert_eq!(
            pile_state(LIGHTER_BURN, Some(&running)),
            Some(PileState::Smoking)
        );
        assert_eq!(pile_state(CHARCOAL, None), Some(PileState::Charcoal));
        assert_eq!(pile_state("default:dirt", None), None);
    }
}
