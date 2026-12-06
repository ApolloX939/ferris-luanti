//! Technic's power tools: energy crystals, batteries, drills, saws, lasers
//! and the like, which run on the charge they hold.
//!
//! A power tool keeps its charge in its wear, which the server sends: full
//! is wear 1, empty is wear 0 (and a new tool is empty). How much a tool
//! holds is in its definition on the server, which clients are not sent, so
//! [`max_charge`] has each of technic's own.
//!
//! A Mk2 or Mk3 mining drill digs more than one node at a time in some
//! modes; each mode is an item of its own, its name ending in the mode's
//! number. [`drill`] reads it and [`Technic::set_drill_mode`] changes it.

use ferris_luanti_proto::inventory::ItemStack;

use ferris_luanti_proto::message::PointedThing;

use super::Technic;
use crate::client::ClientError;
use crate::command::ReplyTiming;
use crate::mods::ModError;
use crate::session::{AuthProvider, Session};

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

/// What a mining drill digs with each use. A Mk1 drill digs one node; a
/// Mk2 has the first four modes, a Mk3 all five.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillMode {
    /// The node pointed at.
    Single,
    /// It and two behind it.
    Deep,
    /// It and one each side.
    Wide,
    /// It and one above and below.
    Tall,
    /// The three by three around it.
    Square,
}

impl DrillMode {
    /// Each mode, in the order a drill moves through them, which is the
    /// number technic gives it, from 1.
    const ALL: [Self; 5] = [
        Self::Single,
        Self::Deep,
        Self::Wide,
        Self::Tall,
        Self::Square,
    ];
}

/// A mining drill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drill {
    /// Its mark, 1 to 3.
    pub mark: u8,
    /// What it digs. `None` for a Mk2 or Mk3 drill that has not been given
    /// a mode yet: its first use gives it [`DrillMode::Single`].
    pub mode: Option<DrillMode>,
}

/// The mining drill in `stack`. `None` if it holds none.
#[must_use]
pub fn drill(stack: &ItemStack) -> Option<Drill> {
    if stack.name == "technic:mining_drill" {
        return Some(Drill {
            mark: 1,
            mode: Some(DrillMode::Single),
        });
    }
    let rest = stack.name.strip_prefix("technic:mining_drill_mk")?;
    let (mark, modes, rest) = match rest.split_at_checked(1)? {
        ("2", rest) => (2, 4, rest),
        ("3", rest) => (3, 5, rest),
        _ => return None,
    };
    let mode = match rest {
        "" => None,
        rest => {
            let number: usize = rest.strip_prefix('_')?.parse().ok()?;
            Some(*DrillMode::ALL[..modes].get(number.checked_sub(1)?)?)
        }
    };
    Some(Drill { mark, mode })
}

/// The Mk2 or Mk3 drill in slot `slot` of the player's main list.
fn drill_with_modes<A: AuthProvider>(session: &Session<A>, slot: u32) -> Option<Drill> {
    let stack = session.inventory().item("main", slot as usize)?;
    drill(stack).filter(|d| d.mark > 1)
}

impl<A: AuthProvider> Technic<'_, A> {
    /// Changes the Mk2 or Mk3 drill in slot `slot` of the player's main list
    /// to `mode`, as a player does: holding it and sneaking, each use moves
    /// it on to the next mode. Waits until the client sees each change. The
    /// drill must be in the hotbar, else
    /// [`InteractError::NoSuchSlot`](crate::session::InteractError::NoSuchSlot).
    /// [`ModError::NoItem`] if the slot holds no Mk2 or Mk3 drill;
    /// [`ModError::NotAvailable`] if the drill has no such mode.
    pub async fn set_drill_mode(
        &mut self,
        slot: u32,
        mode: DrillMode,
    ) -> Result<Drill, ClientError> {
        let mut current = drill_with_modes(self.client.session(), slot).ok_or(ModError::NoItem)?;
        let modes = if current.mark == 2 { 4 } else { 5 };
        if !DrillMode::ALL[..modes].contains(&mode) {
            return Err(ModError::NotAvailable.into());
        }
        let wield = u16::try_from(slot).map_err(|_| ModError::NoItem)?;
        self.client.set_wield_index(wield).await?;
        // from no mode, one use for each mode up to it
        for _ in 0..=modes {
            if current.mode == Some(mode) {
                return Ok(current);
            }
            self.client.use_item_sneaking(PointedThing::Nothing).await?;
            let before = current;
            self.client
                .wait_until(ReplyTiming::default().limit, |s| {
                    drill_with_modes(s, slot).is_some_and(|d| d != before)
                })
                .await?;
            current = drill_with_modes(self.client.session(), slot).ok_or(ModError::NoItem)?;
        }
        Err(ModError::NoAnswer.into())
    }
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

    #[test]
    fn a_drills_name_gives_its_mark_and_mode() {
        let read = |name| drill(&tool(name, 0));
        assert_eq!(
            read("technic:mining_drill"),
            Some(Drill {
                mark: 1,
                mode: Some(DrillMode::Single)
            })
        );
        assert_eq!(
            read("technic:mining_drill_mk2"),
            Some(Drill {
                mark: 2,
                mode: None
            })
        );
        assert_eq!(
            read("technic:mining_drill_mk2_3"),
            Some(Drill {
                mark: 2,
                mode: Some(DrillMode::Wide)
            })
        );
        assert_eq!(
            read("technic:mining_drill_mk3_5"),
            Some(Drill {
                mark: 3,
                mode: Some(DrillMode::Square)
            })
        );
        for name in [
            "technic:mining_drill_mk2_5",
            "technic:mining_drill_mk3_6",
            "technic:chainsaw",
        ] {
            assert_eq!(read(name), None, "{name}");
        }
    }
}
