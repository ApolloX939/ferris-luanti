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
//! their infotext, to four figures (`1.25 kEU`). Each reader is a function of the node's name and
//! metadata, for use where only the session is at hand, and a method of
//! [`Technic`] that looks the node up.

use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::plain;
use crate::client::Client;
use crate::session::AuthProvider;

/// The switching station's node.
const STATION: &str = "technic:switching_station";

/// The power monitor's node.
const MONITOR: &str = "technic:power_monitor";

/// The item that, in a battery box's upgrade slot, adds a tenth to what it
/// holds.
const BATTERY_UPGRADE: &str = "technic:battery";

/// A battery box's two upgrade lists, one slot each.
const UPGRADE_LISTS: [&str; 2] = ["upgrade1", "upgrade2"];

/// The list a generator burns its fuel from.
const FUEL_LIST: &str = "src";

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
        .filter(|u| u.as_deref() == Some(BATTERY_UPGRADE))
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
        let session = self.client.session();
        let name = session.node_name(session.world().node(pos)?.content)?;
        reader(pos, name, session.world().metadata(pos)?)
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
            .set_list(list("upgrade1", Some(ItemStack::new(BATTERY_UPGRADE, 1))));
        box_meta.inventory.set_list(list("upgrade2", None));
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
                upgrades: [Some(BATTERY_UPGRADE.to_string()), None],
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
