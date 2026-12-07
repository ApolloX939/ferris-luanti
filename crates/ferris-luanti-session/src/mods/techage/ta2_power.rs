//! TA2 power beyond the engine: a gearbox that passes axle power on every
//! way, a TA2 power generator that turns it into electricity, and storage:
//! a winch that lifts a weight chest with the power left over, and lets it
//! down to give the power back. A clutch joins or parts two axles.
//!
//! A gearbox turns while it has axle power. A TA2 generator takes axle
//! power on its left and gives up to 24 ku of electricity on its right,
//! through cables, to things such as lamps, which a right click switches
//! once there is power. A winch takes axle power on its right; the weight
//! chest below it, up to 10 nodes down, needs 33 or more stone, cobble,
//! gravel or sand in it, and once there is power the winch lifts it: the
//! chest is no longer a node, but hangs on a rope. A clutch is placed off;
//! a right click engages it (it is an axle then) or parts it, and it tells
//! the storage on its back side (through a gearbox there) to stop or go on.
//!
//! [`gearbox_branches`] plans a generator with a lamp on one side of a
//! gearbox, and a clutch, axles and a winch over a weight chest on the
//! other.

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, read_in, stacks};
use super::steam_age::AXLE;
use super::{Slot, Techage};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Session};

/// A gearbox.
pub const GEARBOX: &str = "techage:gearbox";

/// A gearbox while it turns.
pub const GEARBOX_ON: &str = "techage:gearbox_on";

/// A TA2 power generator.
pub const GENERATOR: &str = "techage:ta2_generator_off";

/// A TA2 power generator while it turns.
pub const GENERATOR_ON: &str = "techage:ta2_generator_on";

/// A clutch, parted (as it is placed).
pub const CLUTCH: &str = "techage:ta2_clutch_off";

/// A clutch, engaged.
pub const CLUTCH_ON: &str = "techage:ta2_clutch_on";

/// A winch.
pub const WINCH: &str = "techage:ta2_winch";

/// The weight chest a winch lifts.
pub const WEIGHT_CHEST: &str = "techage:ta2_weight_chest";

/// The fewest items a weight chest needs for a winch to lift it.
pub const WEIGHT_CHEST_LOAD: u32 = 33;

/// An electric cable (it becomes `techage:electric_cableA` where it bends).
pub const CABLE: &str = "techage:electric_cableS";

/// A simple lamp, off.
pub const LAMP: &str = "techage:simplelamp_off";

/// A simple lamp, lit.
pub const LAMP_ON: &str = "techage:simplelamp_on";

/// A TA3 pump, which a right click starts and stops (it takes no power).
pub const PUMP: &str = "techage:t3_pump";

/// A TA3 pump while it pumps.
pub const PUMP_ON: &str = "techage:t3_pump_on";

/// The parts that are on or off, as `(off, on)`.
const SWITCHED: [(&str, &str); 5] = [
    (GEARBOX, GEARBOX_ON),
    (GENERATOR, GENERATOR_ON),
    (CLUTCH, CLUTCH_ON),
    (LAMP, LAMP_ON),
    (PUMP, PUMP_ON),
];

/// Whether a node named `name` is on: a gearbox or generator turning, a
/// clutch engaged, a lamp lit or a pump pumping. `None` if it is none of these.
pub fn is_on(name: &str) -> Option<bool> {
    SWITCHED.iter().find_map(|(off, on)| {
        if name == *off {
            Some(false)
        } else if name == *on {
            Some(true)
        } else {
            None
        }
    })
}

/// A weight chest, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightChest {
    /// Where it is.
    pub pos: V3s16,
    /// Its 10 slots.
    pub main: Vec<Slot>,
}

impl WeightChest {
    /// How many items it holds.
    pub fn load(&self) -> u32 {
        self.main.iter().flatten().map(|(_, c)| u32::from(*c)).sum()
    }
}

/// The weight chest at `pos`, a node named `name` with `metadata`.
pub fn weight_chest(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<WeightChest> {
    (name == WEIGHT_CHEST).then(|| WeightChest {
        pos,
        main: stacks(metadata, "main"),
    })
}

/// What to build on two sides of a gearbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearboxPlan {
    /// The gearbox.
    pub gearbox: V3s16,
    /// Where the generator goes.
    pub generator: V3s16,
    /// Where the lamp goes.
    pub lamp: V3s16,
    /// Where the clutch goes.
    pub clutch: V3s16,
    /// Where the winch goes.
    pub winch: V3s16,
    /// Where the weight chest goes.
    pub chest: V3s16,
    /// In order: to +z, the generator (placed from its +x side, so its
    /// left meets the gearbox), a cable and a lamp; to -z, the weight chest,
    /// the clutch (placed from its -z side, so its back meets the gearbox),
    /// axles on from it and up, and the winch at their top, over the chest
    /// (placed from its +x side, so its right meets the axles).
    pub build: Vec<Step>,
}

/// How high the winch is over its chest.
const WINCH_HEIGHT: i16 = 3;

/// The plan of what goes beside the gearbox at `gearbox`, on its floor: to
/// +z a generator, a cable and a lamp; to -z a clutch, then axles that go
/// up 3 nodes to a winch, which hangs over a weight chest on the floor.
pub fn gearbox_branches(gearbox: V3s16) -> GearboxPlan {
    let at = |dy: i16, dz: i16| V3s16 {
        y: gearbox.y + dy,
        z: gearbox.z + dz,
        ..gearbox
    };
    let generator = at(0, 1);
    let lamp = at(0, 3);
    let clutch = at(0, -1);
    let chest = at(0, -3);
    let winch = at(WINCH_HEIGHT, -3);
    let mut build = vec![
        Step::new(generator, GENERATOR).facing(Facing::MinusX),
        Step::new(at(0, 2), CABLE),
        Step::new(lamp, LAMP),
        Step::new(chest, WEIGHT_CHEST),
        Step::new(clutch, CLUTCH).facing(Facing::PlusZ),
    ];
    for dy in 0..=WINCH_HEIGHT {
        build.push(Step::new(at(dy, -2), AXLE));
    }
    build.push(Step::new(winch, WINCH).facing(Facing::MinusX));
    GearboxPlan {
        gearbox,
        generator,
        lamp,
        clutch,
        winch,
        chest,
        build,
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// Whether the node at `pos` is on ([`is_on`]). `None` if the client
    /// has none of those there.
    #[must_use]
    pub fn is_on(&self, pos: V3s16) -> Option<bool> {
        is_on_in(self.client.session(), pos)
    }

    /// The weight chest at `pos`. `None` if the client has none there, as
    /// when a winch has lifted it.
    #[must_use]
    pub fn weight_chest(&self, pos: V3s16) -> Option<WeightChest> {
        read_in(self.client.session(), pos, weight_chest)
    }

    /// Puts up to `count` items from slot `from` of the player's main list
    /// into the weight chest at `pos` (it takes only stone, cobble, gravel
    /// and sand). Returns the chest.
    pub async fn load_weight_chest(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<WeightChest, ClientError> {
        self.weight_chest(pos).ok_or(ModError::NotAvailable)?;
        self.move_in(pos, "main", from, count).await?;
        self.weight_chest(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Switches the clutch, lamp or pump at `pos` on or off as a player does,
    /// with a right click, unless it is so already, and waits for it to
    /// change. A lamp only lights when there is power for it.
    pub async fn switch(&mut self, pos: V3s16, on: bool) -> Result<(), ClientError> {
        match self.is_on(pos) {
            None => return Err(ModError::NotAvailable.into()),
            Some(now) if now == on => return Ok(()),
            Some(_) => {}
        }
        self.client.right_click(pos).await?;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                is_on_in(s, pos) == Some(on)
            })
            .await
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_gearbox_branches(&mut self, plan: &GearboxPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

/// Whether the node at `pos` is on, by its name.
fn is_on_in<A: AuthProvider>(session: &Session<A>, pos: V3s16) -> Option<bool> {
    is_on(session.node_name(session.world().node(pos)?.content)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};
    use std::collections::HashSet;

    const AT: V3s16 = V3s16 { x: 7, y: 5, z: -4 };

    #[test]
    fn parts_are_on_or_off_by_name() {
        assert_eq!(is_on(GEARBOX_ON), Some(true));
        assert_eq!(is_on(GENERATOR), Some(false));
        assert_eq!(is_on(CLUTCH_ON), Some(true));
        assert_eq!(is_on(LAMP), Some(false));
        assert_eq!(is_on(WINCH), None);
    }

    #[test]
    fn a_weight_chest_is_read_with_its_load() {
        let mut metadata = NodeMetadata::default();
        let mut items = vec![ItemStack::default(); 10];
        items[0] = ItemStack::new("default:cobble", 30);
        items[4] = ItemStack::new("default:gravel", 5);
        metadata.inventory.set_list(InventoryList {
            name: "main".into(),
            width: 0,
            items,
        });
        let chest = weight_chest(AT, WEIGHT_CHEST, &metadata).unwrap();
        assert_eq!((chest.main.len(), chest.load()), (10, 35));
        assert!(weight_chest(AT, WINCH, &metadata).is_none());
    }

    #[test]
    fn the_gearbox_branches_are_planned_on_both_sides() {
        let plan = gearbox_branches(AT);
        let at = |dy: i16, dz: i16| V3s16 {
            y: AT.y + dy,
            z: AT.z + dz,
            ..AT
        };
        assert_eq!(
            (
                plan.generator,
                plan.lamp,
                plan.clutch,
                plan.chest,
                plan.winch
            ),
            (at(0, 1), at(0, 3), at(0, -1), at(0, -3), at(3, -3))
        );
        let steps = &plan.build;
        assert_eq!(
            steps.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            steps.len()
        );
        let facing = |item: &str| steps.iter().find(|s| s.item == item).unwrap().facing;
        assert_eq!(facing(GENERATOR), Some(Facing::MinusX));
        assert_eq!(facing(CLUTCH), Some(Facing::PlusZ));
        assert_eq!(facing(WINCH), Some(Facing::MinusX));
        // the chest is on the floor before the winch is over it, with room
        // for the rope between
        let index = |item: &str| steps.iter().position(|s| s.item == item).unwrap();
        assert!(index(WEIGHT_CHEST) < index(WINCH));
        assert!(steps.iter().all(|s| s.at != at(1, -3) && s.at != at(2, -3)));
        // each part off the floor is placed beside one before it
        let mut placed = HashSet::from([AT]);
        for step in steps {
            let p = step.at;
            let held = p.y == AT.y
                || [
                    V3s16 { y: p.y - 1, ..p },
                    V3s16 { z: p.z - 1, ..p },
                    V3s16 { z: p.z + 1, ..p },
                ]
                .iter()
                .any(|n| placed.contains(n));
            assert!(held, "{step:?}");
            placed.insert(p);
        }
    }
}
