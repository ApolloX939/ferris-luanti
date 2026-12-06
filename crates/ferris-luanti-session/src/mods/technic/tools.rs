//! Technic's power tools: energy crystals, batteries, drills, saws, lasers
//! and the like, which run on the charge they hold.
//!
//! A power tool keeps its charge in its wear, which the server sends: full
//! is wear 1, empty is wear 0 (and a new tool is empty). How much a tool
//! holds is in its definition on the server, which clients are not sent, so
//! [`max_charge`] has each of technic's own.

use ferris_luanti_proto::inventory::ItemStack;

/// What a power tool holds, in EU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Charge {
    /// What it holds now.
    pub charge: u32,
    /// What it holds when full.
    pub max: u32,
}

impl Charge {
    /// Whether it holds all it can.
    #[must_use]
    pub fn is_full(self) -> bool {
        self.charge >= self.max
    }

    /// Whether it holds nothing.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.charge == 0
    }
}

/// Each of technic's power tools, by item name, and what it holds when
/// full. Each mode of a drill is an item of its own, its name ending in
/// `_` and the mode.
const MAX_CHARGES: [(&str, u32); 16] = [
    ("technic:battery", 10_000),
    ("technic:red_energy_crystal", 50_000),
    ("technic:green_energy_crystal", 150_000),
    ("technic:blue_energy_crystal", 450_000),
    ("technic:chainsaw", 30_000),
    ("technic:flashlight", 30_000),
    ("technic:mining_drill", 50_000),
    ("technic:mining_drill_mk2", 200_000),
    ("technic:mining_drill_mk3", 300_000),
    ("technic:laser_mk1", 50_000),
    ("technic:laser_mk2", 200_000),
    ("technic:laser_mk3", 650_000),
    ("technic:multimeter", 50_000),
    ("technic:prospector", 300_000),
    ("technic:sonic_screwdriver", 15_000),
    ("technic:vacuum", 10_000),
];

/// The drills that have modes.
const DRILLS_WITH_MODES: [&str; 2] = ["technic:mining_drill_mk2", "technic:mining_drill_mk3"];

/// What the power tool `name` holds when full, in EU. `None` if it is not
/// one of technic's.
#[must_use]
pub fn max_charge(name: &str) -> Option<u32> {
    let name = DRILLS_WITH_MODES
        .iter()
        .find(|drill| {
            name.strip_prefix(**drill)
                .and_then(|rest| rest.strip_prefix('_'))
                .is_some_and(|mode| mode.parse::<u8>().is_ok())
        })
        .map_or(name, |drill| *drill);
    MAX_CHARGES
        .iter()
        .find_map(|(tool, max)| (*tool == name).then_some(*max))
}

/// What the power tool in `stack` holds, read from its wear as technic
/// reads it. `None` if it is not one of technic's.
#[must_use]
pub fn tool_charge(stack: &ItemStack) -> Option<Charge> {
    let max = max_charge(&stack.name)?;
    let charge = if stack.wear == 0 {
        0
    } else {
        let per_eu = 65_535.0 / f64::from(max);
        let charge = (65_536.0 - f64::from(stack.wear)) / per_eu + 0.5;
        // a wear of 1 to 65535 gives 0 to max
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let charge = charge.floor() as u32;
        charge.min(max)
    };
    Some(Charge { charge, max })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, wear: u16) -> ItemStack {
        ItemStack {
            wear,
            ..ItemStack::new(name, 1)
        }
    }

    #[test]
    fn each_of_technics_power_tools_has_its_max_charge() {
        for (name, max) in [
            ("technic:battery", 10_000),
            ("technic:red_energy_crystal", 50_000),
            ("technic:green_energy_crystal", 150_000),
            ("technic:blue_energy_crystal", 450_000),
            ("technic:chainsaw", 30_000),
            ("technic:flashlight", 30_000),
            ("technic:mining_drill", 50_000),
            ("technic:mining_drill_mk2", 200_000),
            ("technic:mining_drill_mk2_4", 200_000),
            ("technic:mining_drill_mk3", 300_000),
            ("technic:mining_drill_mk3_5", 300_000),
            ("technic:laser_mk1", 50_000),
            ("technic:laser_mk2", 200_000),
            ("technic:laser_mk3", 650_000),
            ("technic:multimeter", 50_000),
            ("technic:prospector", 300_000),
            ("technic:sonic_screwdriver", 15_000),
            ("technic:vacuum", 10_000),
        ] {
            assert_eq!(max_charge(name), Some(max), "{name}");
        }
        for name in [
            "default:pick_steel",
            "technic:mining_drill_mk4",
            "technic:lv_cable",
        ] {
            assert_eq!(max_charge(name), None, "{name}");
        }
    }

    #[test]
    fn a_power_tools_wear_gives_its_charge() {
        // technic writes wear 65536 - charge * 65535 / max, and 0 for none
        let charge = |name, wear| tool_charge(&tool(name, wear)).unwrap();
        assert_eq!(
            charge("technic:battery", 0),
            Charge {
                charge: 0,
                max: 10_000
            }
        );
        assert!(charge("technic:battery", 0).is_empty());
        assert_eq!(charge("technic:battery", 1).charge, 10_000);
        assert!(charge("technic:battery", 1).is_full());
        // 500 EU: 65536 - round(500 * 6.5535)
        assert_eq!(charge("technic:battery", 62_259).charge, 500);
        // technic writes 1000 of 450000 as 65536 - round(1000 * 0.14563),
        // and reads it back as 1003, as this does
        assert_eq!(charge("technic:blue_energy_crystal", 65_390).charge, 1003);
        assert!(tool_charge(&tool("default:pick_steel", 100)).is_none());
    }
}
