//! The machines of the `technic` modpack.
//!
//! This is `mt-mods/technic`, the maintained one. Technic's machines run on
//! power, in EU, carried by cables of three tiers: LV, MV and HV. A
//! **switching station**, standing on a cable, runs the network of that
//! cable each second: it adds up what the generators supply and what the
//! machines demand, gives the machines power, and stores what is left in
//! **battery boxes**, which give it back when the generators are not enough.
//! A **power monitor** beside the network's cable shows the same figures.
//!
//! Each of them writes what it is doing to its node metadata, which the server
//! sends every client, so these read it from the map the client has, without
//! opening anything. The station and the monitor write their figures only in
//! their infotext, to four figures (`1.25 kEU`).
//!
//! The processing **machines** (grinders, electric furnaces, compressors,
//! extractors, alloy furnaces, centrifuges and freezers) work on what is in
//! their input list while they have power, into their output list. MV and HV
//! machines have two upgrade slots: a battery in one lowers what the machine
//! demands. [`Technic::put_in`], [`Technic::take_output`] and the upgrade
//! methods change their lists as a player does, so the machine must be in
//! reach. Each reader is a function of the node's name and
//! metadata, for use where only the session is at hand, and a method of
//! [`Technic`] that looks the node up.
//!
//! A battery box also charges a **power tool** in its charge slot from what
//! it holds, and takes the charge of one in its discharge slot
//! ([`Technic::charge_tool`], [`Technic::discharge_tool`]). [`tool_charge`]
//! reads what a power tool holds.
//!
//! Technic's **chests**, iron to mithril, sort what they hold and take a
//! label; see [`Chest`].

use ferris_luanti_proto::inventory::{InventoryAction, InventoryLocation, ItemStack};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::{ModError, plain};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Session};

mod chests;
mod tools;

pub use chests::{Chest, ChestLock, ChestMaterial, QuickMove, SortMode, chest};
pub use tools::{
    Charge, Drill, DrillMode, Prospect, Prospector, drill, max_charge, prospector, tool_charge,
};

/// The switching station's node.
const STATION: &str = "technic:switching_station";

/// The power monitor's node.
const MONITOR: &str = "technic:power_monitor";

/// The battery: in a battery box's upgrade slot it adds a tenth to what the
/// box holds; in a machine's, it lowers what the machine demands.
pub const BATTERY: &str = "technic:battery";

/// The control logic unit: in a machine's upgrade slot it sends what the
/// machine makes on through a tube faster.
pub const CONTROL_LOGIC_UNIT: &str = "technic:control_logic_unit";

/// A chest, which in a machine's upgrade slot lets anyone use its lists.
const CHEST: &str = "default:chest";

/// A machine's input and output lists.
const INPUT_LIST: &str = "src";
const OUTPUT_LIST: &str = "dst";

/// A battery box's two upgrade lists, one slot each.
const UPGRADE_LISTS: [&str; 2] = ["upgrade1", "upgrade2"];

/// The list a generator burns its fuel from.
const FUEL_LIST: &str = "src";

/// A battery box's lists for the power tool it charges and the one it takes
/// the charge of, one slot each.
const CHARGE_LIST: &str = "src";
const DISCHARGE_LIST: &str = "dst";

/// How the infotexts of a switching station and a power monitor end when
/// they are on no network; how a station's starts while it finds the
/// network's nodes, when its network takes too long to run and it stops it
/// for a while, and when it runs it only some seconds for the lag it makes.
const NO_NETWORK: &str = "Has No Network";
const BUILDING: &str = "Building Network";
const OVERLOADED: [&str; 2] = ["Network Overloaded", "Restarting Network"];
const THROTTLED: &str = "Polyfuse triggered";

/// What the switching station's and power monitor's infotexts start their
/// figures with.
const SUPPLY: &str = "Supply:";
const DEMAND: &str = "Demand:";

/// The tier of a cable, and of the machines on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Low voltage.
    Lv,
    /// Medium voltage.
    Mv,
    /// High voltage.
    Hv,
}

impl Tier {
    /// The tier a node name such as `technic:lv_generator` starts with, and
    /// the rest of the name.
    fn of(name: &str) -> Option<(Self, &str)> {
        let name = name.strip_prefix("technic:")?;
        [("lv_", Self::Lv), ("mv_", Self::Mv), ("hv_", Self::Hv)]
            .into_iter()
            .find_map(|(prefix, tier)| Some((tier, name.strip_prefix(prefix)?)))
    }

    /// How technic names the tier in metadata fields, such as `LV_EU_supply`.
    fn field(self, field: &str) -> String {
        let tier = match self {
            Self::Lv => "LV",
            Self::Mv => "MV",
            Self::Hv => "HV",
        };
        format!("{tier}_{field}")
    }

    /// What a battery box of the tier holds with no upgrades, in EU.
    fn battery_capacity(self) -> u32 {
        match self {
            Self::Lv => 40_000,
            Self::Mv => 200_000,
            Self::Hv => 1_000_000,
        }
    }
}

/// Whether a switching station runs its network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationStatus {
    /// It runs the network, and shows this second's figures.
    Running,
    /// It stands on no cable of a network.
    NoNetwork,
    /// It is finding the network's nodes.
    Building,
    /// The network took too long to run, or two networks met, and it is
    /// stopped until it restarts.
    Overloaded,
    /// The network makes the server lag, so it runs only some seconds.
    Throttled,
    /// It has not run yet: it was just placed.
    NotStarted,
}

/// A switching station, which runs the network of the cable it stands on.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchingStation {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it runs its network.
    pub status: StationStatus,
    /// What the generators supply and the machines demand, in EU a second
    /// (battery boxes not counted), as it shows them: to four figures. `None`
    /// unless it runs.
    pub reading: Option<(f64, f64)>,
}

/// A fuel generator, which supplies its tier's power while it burns fuel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generator {
    /// Where it is.
    pub pos: V3s16,
    /// Its tier.
    pub tier: Tier,
    /// Whether it burns fuel.
    pub burning: bool,
    /// What it supplies, in EU a second: its tier's (200 for LV) while it
    /// burns.
    pub supply: u32,
    /// How many more seconds the fuel it burns lasts.
    pub burn_time: u32,
    /// How many seconds that fuel lasted from the start.
    pub burn_total: u32,
    /// The fuel waiting to burn, and how much.
    pub fuel: Option<(String, u16)>,
}

/// A battery box, which stores the power the network does not use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryBox {
    /// Where it is.
    pub pos: V3s16,
    /// Its tier.
    pub tier: Tier,
    /// What it holds, in EU.
    pub charge: u32,
    /// What it can hold, in EU: its tier's, and a tenth more for each
    /// battery in its upgrade slots. Technic writes it once the box has run;
    /// until then this is worked out from the tier and upgrades.
    pub max_charge: u32,
    /// How full it shows itself, from 0 to 8, in its node's name.
    pub level: u8,
    /// What it takes from the network this second, to charge.
    pub demand: u32,
    /// What it gives the network this second.
    pub supply: u32,
    /// What is in its two upgrade slots.
    pub upgrades: [Option<String>; 2],
    /// The power tool it charges, if it holds one.
    pub charging: Option<ItemStack>,
    /// The power tool it takes the charge of, if it holds one.
    pub discharging: Option<ItemStack>,
}

/// A power monitor, which shows the figures of the switching station that
/// runs its network.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerMonitor {
    /// Where it is.
    pub pos: V3s16,
    /// The supply and demand it shows, in EU a second, as technic writes
    /// them: to four figures, with a prefix such as `k` past 999. `None` if
    /// it is on no network.
    pub reading: Option<(f64, f64)>,
}

/// A kind of processing machine, which every tier but the ones noted has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineKind {
    /// Grinds ores to dust, cobble to gravel.
    Grinder,
    /// Cooks what a furnace cooks.
    ElectricFurnace,
    /// Presses items into denser ones.
    Compressor,
    /// Extracts dyes, rubber and the like.
    Extractor,
    /// Makes alloys from two inputs (LV and MV).
    AlloyFurnace,
    /// Separates dusts (MV only).
    Centrifuge,
    /// Freezes water and the like (MV only).
    Freezer,
}

impl MachineKind {
    /// Each kind, by the part of its node name after the tier.
    const ALL: [(&str, Self); 7] = [
        ("grinder", Self::Grinder),
        ("electric_furnace", Self::ElectricFurnace),
        ("compressor", Self::Compressor),
        ("extractor", Self::Extractor),
        ("alloy_furnace", Self::AlloyFurnace),
        ("centrifuge", Self::Centrifuge),
        ("freezer", Self::Freezer),
    ];
}

/// What a processing machine is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineStatus {
    /// It works on its input, with power.
    Active,
    /// It has nothing it can work on, or no room for what it makes.
    Idle,
    /// It has something to work on, but not the power.
    Unpowered,
    /// It has not run yet: it was just placed, or is on no network.
    NotStarted,
}

/// A processing machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Where it is.
    pub pos: V3s16,
    /// Its tier.
    pub tier: Tier,
    /// What kind of machine it is.
    pub kind: MachineKind,
    /// What it is doing.
    pub status: MachineStatus,
    /// What it demands of the network, in EU a second: its tier's while it
    /// has something to work on, less with batteries in its upgrade slots.
    pub demand: u32,
    /// How far it is into what it works on, in tenths of a second of its
    /// recipe's time.
    pub progress: u32,
    /// Its input list, slot by slot: an item and how many, `None` for an
    /// empty slot. Two slots for an alloy furnace, one for the others.
    pub input: Vec<Option<(String, u16)>>,
    /// Its output list, four slots.
    pub output: Vec<Option<(String, u16)>>,
    /// What is in its two upgrade slots. An LV machine has none that work.
    pub upgrades: [Option<String>; 2],
}

/// The text of the metadata field `name`, if it has one.
fn field<'m>(metadata: &'m NodeMetadata, name: &str) -> Option<&'m str> {
    std::str::from_utf8(metadata.field(name)?).ok()
}

/// The number in the metadata field `name`, 0 if it has none.
fn number(metadata: &NodeMetadata, name: &str) -> u32 {
    field(metadata, name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// The lines of a node's infotext, as it reads.
fn infotext(metadata: &NodeMetadata) -> Vec<String> {
    plain(field(metadata, "infotext").unwrap_or(""))
        .lines()
        .map(str::to_string)
        .collect()
}

/// The supply and demand in an infotext such as `Power Monitor. Supply:
/// 1.2 kEU Demand: 50 EU`.
fn figures(lines: &[String]) -> Option<(f64, f64)> {
    let words: Vec<&str> = lines.iter().flat_map(|l| l.split_whitespace()).collect();
    let after = |label: &str| {
        let at = words.iter().position(|w| *w == label)?;
        let value: f64 = words.get(at + 1)?.parse().ok()?;
        let prefix = words.get(at + 2)?.strip_suffix("EU")?;
        let scale = match prefix {
            "" => 1.0,
            "m" => 1e-3,
            "k" => 1e3,
            "M" => 1e6,
            "G" => 1e9,
            "T" => 1e12,
            _ => return None,
        };
        Some(value * scale)
    };
    Some((after(SUPPLY)?, after(DEMAND)?))
}

/// The item in slot 0 of `list`, if it holds one.
fn item_in(metadata: &NodeMetadata, list: &str) -> Option<ItemStack> {
    metadata
        .inventory
        .list(list)?
        .items
        .first()
        .filter(|s| !s.name.is_empty())
        .cloned()
}

/// The stacks of `list`, slot by slot.
fn stacks(metadata: &NodeMetadata, list: &str) -> Vec<Option<(String, u16)>> {
    metadata.inventory.list(list).map_or_else(Vec::new, |l| {
        l.items
            .iter()
            .map(|s| (!s.name.is_empty()).then(|| (s.name.clone(), s.count)))
            .collect()
    })
}

/// Reads a processing machine from its node name and metadata. `None` if
/// the node is not one.
#[must_use]
pub fn machine(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Machine> {
    let (tier, rest) = Tier::of(name)?;
    let rest = rest.strip_suffix("_active").unwrap_or(rest);
    let kind = MachineKind::ALL
        .iter()
        .find_map(|(n, kind)| (*n == rest).then_some(*kind))?;
    let lines = infotext(metadata);
    let first = lines.first().map_or("", String::as_str);
    let status = [
        (" Active", MachineStatus::Active),
        (" Idle", MachineStatus::Idle),
        (" Unpowered", MachineStatus::Unpowered),
    ]
    .into_iter()
    .find_map(|(end, status)| first.ends_with(end).then_some(status))
    .unwrap_or(MachineStatus::NotStarted);
    Some(Machine {
        pos,
        tier,
        kind,
        status,
        demand: number(metadata, &tier.field("EU_demand")),
        progress: number(metadata, "src_time"),
        input: stacks(metadata, INPUT_LIST),
        output: stacks(metadata, OUTPUT_LIST),
        upgrades: UPGRADE_LISTS.map(|list| item_in(metadata, list).map(|s| s.name)),
    })
}

/// Reads the node at `pos` with `reader`, from the map `session` has.
fn read_in<A: AuthProvider, T>(
    session: &Session<A>,
    pos: V3s16,
    reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
) -> Option<T> {
    let name = session.node_name(session.world().node(pos)?.content)?;
    reader(pos, name, session.world().metadata(pos)?)
}

/// Reads a switching station from its node name and metadata. `None` if the
/// node is not one.
#[must_use]
pub fn switching_station(
    pos: V3s16,
    name: &str,
    metadata: &NodeMetadata,
) -> Option<SwitchingStation> {
    if name != STATION {
        return None;
    }
    let lines = infotext(metadata);
    let text = lines.join(" ");
    let reading = figures(&lines);
    let status = if reading.is_some() {
        StationStatus::Running
    } else if text.ends_with(NO_NETWORK) {
        StationStatus::NoNetwork
    } else if text.starts_with(BUILDING) {
        StationStatus::Building
    } else if OVERLOADED.iter().any(|o| text.contains(o)) {
        StationStatus::Overloaded
    } else if text.starts_with(THROTTLED) {
        StationStatus::Throttled
    } else {
        StationStatus::NotStarted
    };
    Some(SwitchingStation {
        pos,
        status,
        reading,
    })
}

/// Reads a fuel generator from its node name and metadata. `None` if the
/// node is not one.
#[must_use]
pub fn generator(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Generator> {
    let (tier, rest) = Tier::of(name)?;
    let burning = match rest {
        "generator" => false,
        "generator_active" => true,
        _ => return None,
    };
    Some(Generator {
        pos,
        tier,
        burning,
        supply: number(metadata, &tier.field("EU_supply")),
        burn_time: number(metadata, "burn_time"),
        burn_total: number(metadata, "burn_totaltime"),
        fuel: item_in(metadata, FUEL_LIST).map(|s| (s.name, s.count)),
    })
}

/// Reads a battery box from its node name and metadata. `None` if the node
/// is not one.
#[must_use]
pub fn battery_box(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<BatteryBox> {
    let (tier, rest) = Tier::of(name)?;
    let level: u8 = rest.strip_prefix("battery_box")?.parse().ok()?;
    let upgrades = UPGRADE_LISTS.map(|list| item_in(metadata, list).map(|s| s.name));
    let batteries = upgrades
        .iter()
        .filter(|u| u.as_deref() == Some(BATTERY))
        .count();
    let batteries = u32::try_from(batteries).unwrap_or(0);
    Some(BatteryBox {
        pos,
        tier,
        charge: number(metadata, "internal_EU_charge"),
        max_charge: Some(number(metadata, "internal_EU_charge_max"))
            .filter(|m| *m > 0)
            .unwrap_or(tier.battery_capacity() / 10 * (10 + batteries)),
        level,
        demand: number(metadata, &tier.field("EU_demand")),
        supply: number(metadata, &tier.field("EU_supply")),
        upgrades,
        charging: item_in(metadata, CHARGE_LIST),
        discharging: item_in(metadata, DISCHARGE_LIST),
    })
}

/// Reads a power monitor from its node name and metadata. `None` if the node
/// is not one.
#[must_use]
pub fn power_monitor(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<PowerMonitor> {
    if name != MONITOR {
        return None;
    }
    Some(PowerMonitor {
        pos,
        reading: figures(&infotext(metadata)),
    })
}

/// What the `technic` modpack's machines offer. See
/// [`mods::technic`](crate::mods::technic).
pub struct Technic<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> Technic<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    /// Reads the machine at `pos` with `reader`, from the map the client
    /// has.
    fn read<T>(
        &self,
        pos: V3s16,
        reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
    ) -> Option<T> {
        read_in(self.client.session(), pos, reader)
    }

    /// The switching station at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn switching_station(&self, pos: V3s16) -> Option<SwitchingStation> {
        self.read(pos, switching_station)
    }

    /// The fuel generator at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn generator(&self, pos: V3s16) -> Option<Generator> {
        self.read(pos, generator)
    }

    /// The battery box at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn battery_box(&self, pos: V3s16) -> Option<BatteryBox> {
        self.read(pos, battery_box)
    }

    /// The power monitor at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn power_monitor(&self, pos: V3s16) -> Option<PowerMonitor> {
        self.read(pos, power_monitor)
    }

    /// The processing machine at `pos`. `None` if the client has none
    /// there.
    #[must_use]
    pub fn machine(&self, pos: V3s16) -> Option<Machine> {
        self.read(pos, machine)
    }

    /// Puts up to `count` items from slot `from` of the player's main list
    /// into the input of the machine at `pos`: in the first input slot that
    /// is empty or holds the same item. Waits until the client sees them
    /// leave the player. [`ModError::NotAvailable`] if the client has no
    /// machine there; [`ModError::NoItem`] if slot `from` is empty;
    /// [`ModError::NotEmpty`] if no input slot has room for the item.
    pub async fn put_in(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<Machine, ClientError> {
        let current = self.known(pos, machine)?;
        let stack = self.main_stack(from)?;
        let to = current
            .input
            .iter()
            .position(|s| s.as_ref().is_none_or(|(name, _)| *name == stack.name))
            .ok_or(ModError::NotEmpty)?;
        let count = count.min(stack.count);
        let left = stack.count - count;
        let action = InventoryAction::Move {
            count,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: INPUT_LIST.to_string(),
            to_index: u32::try_from(to).unwrap_or(0),
        };
        self.client.inventory_action(action).await?;
        self.wait_for_player(|main| {
            main.get(from as usize).is_some_and(|s| {
                if left == 0 {
                    s.name.is_empty()
                } else {
                    s.count == left
                }
            })
        })
        .await?;
        // the machine's lists come after the player's
        let before = current.input.get(to).cloned().flatten();
        self.wait_for(pos, machine, |m| {
            m.input.get(to).cloned().flatten() != before
        })
        .await
    }

    /// Takes everything out of the output of the machine at `pos`, into the
    /// player's main list, and waits until the client sees the player have
    /// it. What the main list has no room for stays, and the server then
    /// does not answer, [`ModError::NoAnswer`]. [`ModError::NotAvailable`]
    /// if the client has no machine there.
    pub async fn take_output(&mut self, pos: V3s16) -> Result<Machine, ClientError> {
        let current = self.known(pos, machine)?;
        let mut expected: Vec<(String, u32)> = Vec::new();
        for (slot, stack) in current.output.iter().enumerate() {
            let Some((name, count)) = stack else { continue };
            let action = InventoryAction::MoveSomewhere {
                count: *count,
                from: InventoryLocation::NodeMeta(pos),
                from_list: OUTPUT_LIST.to_string(),
                from_index: u32::try_from(slot).unwrap_or(0),
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".to_string(),
            };
            self.client.inventory_action(action).await?;
            match expected.iter_mut().find(|(n, _)| n == name) {
                Some((_, total)) => *total += u32::from(*count),
                None => expected.push((name.clone(), self.player_count(name) + u32::from(*count))),
            }
        }
        self.wait_for_player(|main| {
            expected.iter().all(|(name, total)| {
                let held: u32 = main
                    .iter()
                    .filter(|s| s.name == *name)
                    .map(|s| u32::from(s.count))
                    .sum();
                held >= *total
            })
        })
        .await?;
        // the machine's lists come after the player's, at the end of the
        // server's step: wait for each slot taken from to change, as the
        // machine may already fill it again
        self.wait_for(pos, machine, |m| {
            m.output
                .iter()
                .zip(&current.output)
                .all(|(now, before)| before.is_none() || now != before)
        })
        .await
    }

    /// Puts the upgrade in slot `from` of the player's main list into
    /// upgrade slot `slot` (0 or 1) of the MV or HV machine at `pos`, and
    /// waits until the client sees it there. [`ModError::NotAvailable`] if
    /// the client has no such machine there, or it is LV;
    /// [`ModError::NoItem`] if slot `from` holds no [`BATTERY`],
    /// [`CONTROL_LOGIC_UNIT`] or chest, or there is no slot `slot`;
    /// [`ModError::NotEmpty`] if the upgrade slot holds one.
    pub async fn add_machine_upgrade(
        &mut self,
        pos: V3s16,
        from: u32,
        slot: usize,
    ) -> Result<Machine, ClientError> {
        let current = self.upgradable(pos)?;
        let item = self.main_stack(from)?.name;
        if ![BATTERY, CONTROL_LOGIC_UNIT, CHEST].contains(&item.as_str()) {
            return Err(ModError::NoItem.into());
        }
        if current
            .upgrades
            .get(slot)
            .ok_or(ModError::NoItem)?
            .is_some()
        {
            return Err(ModError::NotEmpty.into());
        }
        let action = InventoryAction::Move {
            count: 1,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: UPGRADE_LISTS[slot].to_string(),
            to_index: 0,
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, machine, |m| {
            m.upgrades[slot].as_deref() == Some(item.as_str())
        })
        .await
    }

    /// Takes the upgrade out of upgrade slot `slot` (0 or 1) of the MV or HV
    /// machine at `pos`, into the player's main list, and waits until the
    /// client sees the slot empty. [`ModError::NotAvailable`] as for
    /// [`add_machine_upgrade`](Self::add_machine_upgrade);
    /// [`ModError::NoItem`] if the slot holds none.
    pub async fn remove_machine_upgrade(
        &mut self,
        pos: V3s16,
        slot: usize,
    ) -> Result<Machine, ClientError> {
        let current = self.upgradable(pos)?;
        if current
            .upgrades
            .get(slot)
            .ok_or(ModError::NoItem)?
            .is_none()
        {
            return Err(ModError::NoItem.into());
        }
        let action = InventoryAction::MoveSomewhere {
            count: 1,
            from: InventoryLocation::NodeMeta(pos),
            from_list: UPGRADE_LISTS[slot].to_string(),
            from_index: 0,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".to_string(),
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, machine, |m| m.upgrades[slot].is_none())
            .await
    }

    /// Puts the power tool in slot `from` of the player's main list into the
    /// battery box at `pos` to charge, and waits until the client sees it
    /// there. The box charges it each second from what it holds.
    /// [`ModError::NotAvailable`] if the client has no battery box there;
    /// [`ModError::NoItem`] if slot `from` holds no power tool;
    /// [`ModError::NotEmpty`] if the box charges one already.
    pub async fn charge_tool(&mut self, pos: V3s16, from: u32) -> Result<BatteryBox, ClientError> {
        self.put_tool(pos, from, CHARGE_LIST).await
    }

    /// Puts the power tool in slot `from` of the player's main list into the
    /// battery box at `pos` for the box to take its charge, and waits until
    /// the client sees it there. Errors as for
    /// [`charge_tool`](Self::charge_tool).
    pub async fn discharge_tool(
        &mut self,
        pos: V3s16,
        from: u32,
    ) -> Result<BatteryBox, ClientError> {
        self.put_tool(pos, from, DISCHARGE_LIST).await
    }

    /// Takes the power tools out of the battery box at `pos`, into the
    /// player's main list, and waits until the client sees the box without
    /// them. [`ModError::NotAvailable`] if the client has no battery box
    /// there.
    pub async fn take_tools(&mut self, pos: V3s16) -> Result<BatteryBox, ClientError> {
        let battery = self.known(pos, battery_box)?;
        for (list, tool) in [
            (CHARGE_LIST, &battery.charging),
            (DISCHARGE_LIST, &battery.discharging),
        ] {
            if tool.is_none() {
                continue;
            }
            let action = InventoryAction::MoveSomewhere {
                count: 1,
                from: InventoryLocation::NodeMeta(pos),
                from_list: list.to_string(),
                from_index: 0,
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".to_string(),
            };
            self.client.inventory_action(action).await?;
        }
        // the box's lists come after the player's
        self.wait_for(pos, battery_box, |b| {
            b.charging.is_none() && b.discharging.is_none()
        })
        .await
    }

    /// Puts the power tool in slot `from` of the player's main list into
    /// `list` of the battery box at `pos`. See
    /// [`charge_tool`](Self::charge_tool).
    async fn put_tool(
        &mut self,
        pos: V3s16,
        from: u32,
        list: &'static str,
    ) -> Result<BatteryBox, ClientError> {
        let battery = self.known(pos, battery_box)?;
        let tool = self.main_stack(from)?;
        if max_charge(&tool.name).is_none() {
            return Err(ModError::NoItem.into());
        }
        let slot = |b: &BatteryBox| {
            if list == CHARGE_LIST {
                b.charging.clone()
            } else {
                b.discharging.clone()
            }
        };
        if slot(&battery).is_some() {
            return Err(ModError::NotEmpty.into());
        }
        let action = InventoryAction::Move {
            count: 1,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: list.to_string(),
            to_index: 0,
        };
        self.client.inventory_action(action).await?;
        self.wait_for(pos, battery_box, |b| slot(b).is_some()).await
    }

    /// The node at `pos` as `reader` reads it, from the map the client has.
    /// [`ModError::NotAvailable`] if `reader` finds none there.
    fn known<T>(
        &self,
        pos: V3s16,
        reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
    ) -> Result<T, ClientError> {
        self.read(pos, reader)
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// Waits until the node at `pos`, as `reader` reads it from the map the
    /// client has, is as `done` says, at most [`ReplyTiming::limit`].
    async fn wait_for<T>(
        &mut self,
        pos: V3s16,
        reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
        done: impl Fn(&T) -> bool,
    ) -> Result<T, ClientError> {
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read_in(s, pos, reader).is_some_and(|t| done(&t))
            })
            .await?;
        self.known(pos, reader)
    }

    /// The MV or HV machine at `pos`. [`ModError::NotAvailable`] if the
    /// client has none there.
    fn upgradable(&self, pos: V3s16) -> Result<Machine, ClientError> {
        let machine = self.known(pos, machine)?;
        if machine.tier == Tier::Lv {
            return Err(ModError::NotAvailable.into());
        }
        Ok(machine)
    }

    /// The stack in slot `from` of the player's main list.
    /// [`ModError::NoItem`] if it is empty.
    fn main_stack(&self, from: u32) -> Result<ItemStack, ClientError> {
        self.client
            .session()
            .inventory()
            .list("main")
            .and_then(|l| l.items.get(from as usize))
            .filter(|s| !s.name.is_empty())
            .cloned()
            .ok_or_else(|| ModError::NoItem.into())
    }

    /// How many of `name` the player has in their main list.
    fn player_count(&self, name: &str) -> u32 {
        self.client
            .session()
            .inventory()
            .list("main")
            .map_or(0, |l| {
                l.items
                    .iter()
                    .filter(|s| s.name == name)
                    .map(|s| u32::from(s.count))
                    .sum()
            })
    }

    /// Waits until the player's main list is as `done` says, at most
    /// [`ReplyTiming::limit`].
    async fn wait_for_player(
        &mut self,
        done: impl Fn(&[ItemStack]) -> bool,
    ) -> Result<(), ClientError> {
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                s.inventory().list("main").is_some_and(|l| done(&l.items))
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::InventoryList;

    const POS: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn metadata(fields: &[(&str, &str)]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata
    }

    fn list(name: &str, item: Option<ItemStack>) -> InventoryList {
        InventoryList {
            name: name.to_string(),
            width: 0,
            items: vec![item.unwrap_or_else(ItemStack::empty)],
        }
    }

    #[test]
    fn a_switching_stations_infotext_gives_its_figures_and_status() {
        // technic puts no-break spaces around a figure
        let running = metadata(&[(
            "infotext",
            "Switching Station. Supply:\u{a0}1.2\u{a0}kEU Demand:\u{a0}50\u{a0}EU",
        )]);
        let read = switching_station(POS, STATION, &running).unwrap();
        assert_eq!(
            read,
            SwitchingStation {
                pos: POS,
                status: StationStatus::Running,
                reading: Some((1200.0, 50.0)),
            }
        );
        for (text, status) in [
            ("Switching Station Has No Network", StationStatus::NoNetwork),
            ("Building Network: 12 Nodes", StationStatus::Building),
            (
                "Switching Station Network Overloaded, Restart in 1500ms",
                StationStatus::Overloaded,
            ),
            (
                "Switching Station Restarting Network",
                StationStatus::Overloaded,
            ),
            (
                "Polyfuse triggered, current efficiency: 50%, generated lag: 120 ms",
                StationStatus::Throttled,
            ),
            ("Switching Station", StationStatus::NotStarted),
        ] {
            let read = switching_station(POS, STATION, &metadata(&[("infotext", text)])).unwrap();
            assert_eq!((read.status, read.reading), (status, None), "{text}");
        }
        assert!(switching_station(POS, MONITOR, &running).is_none());
    }

    #[test]
    fn a_generators_node_and_metadata_give_its_fuel_and_supply() {
        let mut burning = metadata(&[
            ("MV_EU_supply", "600"),
            ("burn_time", "12"),
            ("burn_totaltime", "40"),
        ]);
        burning.inventory.set_list(list(
            FUEL_LIST,
            Some(ItemStack::new("default:coal_lump", 9)),
        ));
        let read = generator(POS, "technic:mv_generator_active", &burning).unwrap();
        assert_eq!(
            read,
            Generator {
                pos: POS,
                tier: Tier::Mv,
                burning: true,
                supply: 600,
                burn_time: 12,
                burn_total: 40,
                fuel: Some(("default:coal_lump".to_string(), 9)),
            }
        );
        let mut idle = metadata(&[]);
        idle.inventory.set_list(list(FUEL_LIST, None));
        let read = generator(POS, "technic:lv_generator", &idle).unwrap();
        assert!(!read.burning && read.fuel.is_none() && read.supply == 0);
        assert!(generator(POS, "technic:lv_battery_box0", &idle).is_none());
    }

    #[test]
    fn a_battery_boxs_node_and_metadata_give_its_charge_and_capacity() {
        let mut box_meta = metadata(&[
            ("internal_EU_charge", "12000"),
            ("internal_EU_charge_max", "44000"),
            ("LV_EU_demand", "1000"),
            ("LV_EU_supply", "0"),
        ]);
        box_meta
            .inventory
            .set_list(list("upgrade1", Some(ItemStack::new(BATTERY, 1))));
        box_meta.inventory.set_list(list("upgrade2", None));
        let tool = ItemStack {
            wear: 1,
            ..ItemStack::new("technic:battery", 1)
        };
        box_meta.inventory.set_list(list("src", Some(tool.clone())));
        box_meta.inventory.set_list(list("dst", None));
        let read = battery_box(POS, "technic:lv_battery_box3", &box_meta).unwrap();
        assert_eq!(
            read,
            BatteryBox {
                pos: POS,
                tier: Tier::Lv,
                charge: 12000,
                max_charge: 44000,
                level: 3,
                demand: 1000,
                supply: 0,
                upgrades: [Some(BATTERY.to_string()), None],
                charging: Some(tool),
                discharging: None,
            }
        );
        // before it has run
        assert_eq!(
            battery_box(POS, "technic:hv_battery_box0", &metadata(&[]))
                .unwrap()
                .max_charge,
            1_000_000
        );
        assert!(battery_box(POS, "technic:lv_generator", &box_meta).is_none());
    }

    #[test]
    fn a_machines_node_and_metadata_give_its_status_and_lists() {
        let mut working = metadata(&[
            ("infotext", "MV Grinder Active\nDemand: 450\u{a0}EU"),
            ("MV_EU_demand", "450"),
            ("src_time", "12"),
        ]);
        working
            .inventory
            .set_list(list(INPUT_LIST, Some(ItemStack::new("default:cobble", 7))));
        working.inventory.set_list(InventoryList {
            name: OUTPUT_LIST.to_string(),
            width: 0,
            items: vec![
                ItemStack::new("default:gravel", 2),
                ItemStack::empty(),
                ItemStack::empty(),
                ItemStack::empty(),
            ],
        });
        working
            .inventory
            .set_list(list("upgrade1", Some(ItemStack::new(BATTERY, 1))));
        working.inventory.set_list(list("upgrade2", None));
        let read = machine(POS, "technic:mv_grinder_active", &working).unwrap();
        assert_eq!(
            read,
            Machine {
                pos: POS,
                tier: Tier::Mv,
                kind: MachineKind::Grinder,
                status: MachineStatus::Active,
                demand: 450,
                progress: 12,
                input: vec![Some(("default:cobble".to_string(), 7))],
                output: vec![Some(("default:gravel".to_string(), 2)), None, None, None],
                upgrades: [Some(BATTERY.to_string()), None],
            }
        );
        for (text, status) in [
            ("LV Electric Furnace Idle", MachineStatus::Idle),
            ("LV Electric Furnace Unpowered", MachineStatus::Unpowered),
            ("LV Electric Furnace", MachineStatus::NotStarted),
        ] {
            let read = machine(
                POS,
                "technic:lv_electric_furnace",
                &metadata(&[("infotext", text)]),
            )
            .unwrap();
            assert_eq!(
                (read.kind, read.status),
                (MachineKind::ElectricFurnace, status),
                "{text}"
            );
        }
        assert!(machine(POS, "technic:lv_generator", &working).is_none());
        assert!(machine(POS, "technic:lv_battery_box0", &working).is_none());
    }

    #[test]
    fn a_power_monitors_infotext_gives_its_figures() {
        let running = metadata(&[(
            "infotext",
            "Power Monitor. Supply: 200\u{a0}EU Demand: 1.25\u{a0}kEU",
        )]);
        assert_eq!(
            power_monitor(POS, MONITOR, &running).unwrap().reading,
            Some((200.0, 1250.0))
        );
        let lone = metadata(&[("infotext", "Power Monitor Has No Network")]);
        assert_eq!(power_monitor(POS, MONITOR, &lone).unwrap().reading, None);
    }
}
