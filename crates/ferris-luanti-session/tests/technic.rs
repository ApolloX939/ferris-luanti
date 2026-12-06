//! Integration tests against the `technic` and `technic-armor` test servers
//! from `docker/mods-test`: Minetest Game with Technic, in survival, and the
//! same with 3d_armor.
//!
//! These are opt-in (`#[ignore]`):
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test technic -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_TECHNIC_SERVER` and `FERRIS_LUANTI_TECHNIC_ARMOR_SERVER`
//! to override the addresses (default `127.0.0.1:30019` and
//! `127.0.0.1:30020`). Only ever point these at throwaway servers.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::mods::ModError;
use ferris_luanti_session::mods::technic::{
    BATTERY, Charge, Chest, ChestLock, ChestMaterial, Drill, DrillMode, MachineKind, MachineStatus,
    Prospect, Prospector, QuickMove, SortMode, StationStatus, Tier, battery_box, chest, drill,
    machine, power_monitor, switching_station, tool_charge,
};
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

/// The test servers.
#[derive(Clone, Copy)]
enum Server {
    /// Technic alone.
    Technic,
    /// Technic with 3d_armor.
    TechnicArmor,
}

impl Server {
    fn addr(self) -> String {
        let (variable, default) = match self {
            Self::Technic => ("FERRIS_LUANTI_TECHNIC_SERVER", "127.0.0.1:30019"),
            Self::TechnicArmor => ("FERRIS_LUANTI_TECHNIC_ARMOR_SERVER", "127.0.0.1:30020"),
        };
        std::env::var(variable).unwrap_or_else(|_| default.to_string())
    }
}

/// Joins `server` under a name no earlier run used, and waits to be placed.
async fn join(server: Server, tag: &str) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server.addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the technic server; is docker/mods-test running?");
    client.wait_ready().await.expect("join");
    wait_until(&mut client, "a position and health", |c| {
        c.session().player().position().is_some() && c.session().player().hp().is_some()
    })
    .await;
    client
}

/// Reads events until `done` says the client has what the test waits for.
async fn wait_until(
    client: &mut TestClient,
    what: &str,
    mut done: impl FnMut(&TestClient) -> bool,
) {
    timeout(Duration::from_secs(30), async {
        while !done(client) {
            client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// Waits for the test mod's chat line that starts with `prefix`, and gives
/// the three numbers after it.
async fn reported(client: &mut TestClient, prefix: &str) -> V3s16 {
    let line = timeout(Duration::from_secs(30), async {
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if let Event::Chat { message, .. } = event
                && let Some(rest) = message.strip_prefix(prefix)
            {
                return rest.to_string();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {prefix}"));
    let n: Vec<i16> = line.split(' ').map(|w| w.parse().unwrap()).collect();
    V3s16 {
        x: n[0],
        y: n[1],
        z: n[2],
    }
}

/// Teleports the player to stand at `at`, and waits to be there.
async fn go_to(client: &mut TestClient, at: V3s16) {
    client
        .send_command("teleport", &format!("{},{},{}", at.x, at.y, at.z))
        .await
        .unwrap();
    wait_until(client, "the teleport", |c| {
        c.session().player().position().is_some_and(|p| {
            (p.x - f32::from(at.x)).abs() < 0.5 && (p.z - f32::from(at.z)).abs() < 0.5
        })
    })
    .await;
}

/// Reads events for `time`, and gives the least health the player had.
async fn least_health(client: &mut TestClient, time: Duration) -> u16 {
    let mut least = client.session().player().hp().unwrap();
    let _ = timeout(time, async {
        loop {
            client.next_event().await.unwrap().unwrap();
            least = least.min(client.session().player().hp().unwrap_or(least));
        }
    })
    .await;
    least
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_radiation_hurts_no_player_without_3d_armor() {
    // technic's radiation protection, on by default, hurts a player only by
    // the armor group 3d_armor gives; 2 nodes from the uranium it would
    // otherwise hurt about 3 HP/s
    let mut client = join(Server::Technic, "radnoarmor").await;
    client.send_command("ft_radiation", "").await.unwrap();
    let source = reported(&mut client, "ferris_test: uranium at ").await;
    go_to(
        &mut client,
        V3s16 {
            x: source.x - 2,
            ..source
        },
    )
    .await;
    assert_eq!(least_health(&mut client, Duration::from_secs(10)).await, 20);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic-armor server from docker/mods-test"]
async fn live_radiation_hurts_from_a_distance_but_not_through_lead_or_far_away() {
    // a uranium block (radioactive 4: technic makes it natural uranium) with
    // lead blocks 2 and 3 nodes from it along +x. Technic hurts
    // strength^2 / distance^2 HP/s (to the player's middle), and nothing
    // under 0.2: 8 nodes away that is about 0.25, two lead blocks cut it to
    // about 0.16, and 10 nodes away it is about 0.16.
    let mut open = join(Server::TechnicArmor, "radopen").await;
    open.send_command("ft_radiation", "").await.unwrap();
    let source = reported(&mut open, "ferris_test: uranium at ").await;
    let mut shielded = join(Server::TechnicArmor, "radlead").await;
    let mut far = join(Server::TechnicArmor, "radfar").await;
    let at = |dx: i16, dz: i16| V3s16 {
        x: source.x + dx,
        z: source.z + dz,
        ..source
    };
    go_to(&mut open, at(-8, 0)).await;
    go_to(&mut shielded, at(8, 0)).await;
    go_to(&mut far, at(0, 10)).await;

    // a hit comes about one second in four, so 25 seconds misses it once in
    // a thousand runs
    let time = Duration::from_secs(25);
    let (open_least, shielded_least, far_least) = tokio::join!(
        least_health(&mut open, time),
        least_health(&mut shielded, time),
        least_health(&mut far, time),
    );
    assert!(open_least < 20, "the open player was not hurt");
    assert_eq!(shielded_least, 20, "the player behind lead was hurt");
    assert_eq!(far_least, 20, "the far player was hurt");
    for mut client in [open, shielded, far] {
        client.disconnect().await.unwrap();
    }
}

/// The places in a network the test mod builds (`/ft_technic`), from its
/// corner.
struct Network {
    corner: V3s16,
}

impl Network {
    /// A place on the cable line (`dy` 0) or on top of it (`dy` 1).
    fn at(&self, dx: i16, dy: i16, dz: i16) -> V3s16 {
        V3s16 {
            x: self.corner.x + dx,
            y: self.corner.y + dy,
            z: self.corner.z + dz,
        }
    }

    fn station(&self) -> V3s16 {
        self.at(0, 1, 0)
    }

    fn generator(&self) -> V3s16 {
        self.at(1, 1, 0)
    }

    fn battery_box(&self) -> V3s16 {
        self.at(2, 1, 0)
    }

    fn monitor(&self) -> V3s16 {
        self.at(3, 1, 0)
    }
}

fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

/// Reads the machine at `pos` with `reader`, from the map the client has.
fn read<T>(
    client: &TestClient,
    pos: V3s16,
    reader: fn(V3s16, &str, &NodeMetadata) -> Option<T>,
) -> Option<T> {
    let name = node_at(client, pos)?;
    reader(pos, &name, client.session().world().metadata(pos)?)
}

/// Has the test mod build a new LV network (see `/ft_technic`), goes to
/// stand by it, and waits for its switching station to be in sight.
async fn new_network(client: &mut TestClient, options: &str) -> Network {
    client.send_command("ft_technic", options).await.unwrap();
    let corner = reported(client, "ferris_test: technic network at ").await;
    let network = Network { corner };
    go_to(client, network.at(2, 0, 4)).await;
    let station = network.station();
    wait_until(client, "the network", |c| {
        node_at(c, station).as_deref() == Some("technic:switching_station")
    })
    .await;
    network
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_power_network_is_read_from_the_map() {
    let mut client = join(Server::Technic, "power").await;
    let network = new_network(&mut client, "").await;

    // the generator burns coal for 200 EU, the lamp takes 50
    wait_until(&mut client, "the station to run", |c| {
        read(c, network.station(), switching_station)
            .is_some_and(|s| s.reading == Some((200.0, 50.0)))
    })
    .await;
    let station = client
        .technic()
        .switching_station(network.station())
        .unwrap();
    assert_eq!(station.status, StationStatus::Running, "{station:?}");

    let generator = client.technic().generator(network.generator()).unwrap();
    assert_eq!(generator.tier, Tier::Lv);
    assert!(generator.burning, "{generator:?}");
    assert_eq!(generator.supply, 200);
    assert!(generator.burn_time > 0 && generator.burn_time <= generator.burn_total);
    assert_eq!(
        generator.fuel.as_ref().map(|(name, _)| name.as_str()),
        Some("default:coal_lump"),
        "{generator:?}"
    );

    // the rest charges the battery box
    let battery = client.technic().battery_box(network.battery_box()).unwrap();
    assert_eq!((battery.tier, battery.max_charge), (Tier::Lv, 40_000));
    let start = battery.charge;
    wait_until(&mut client, "the battery box to charge", |c| {
        read(c, network.battery_box(), battery_box).is_some_and(|b| b.charge > start)
    })
    .await;

    // the monitor writes the station's figures once a second, a few seconds
    // after it joins the network
    wait_until(&mut client, "the power monitor", |c| {
        read(c, network.monitor(), power_monitor).is_some_and(|m| m.reading.is_some())
    })
    .await;
    let monitor = client.technic().power_monitor(network.monitor()).unwrap();
    assert_eq!(monitor.reading, Some((200.0, 50.0)), "{monitor:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_battery_box_keeps_a_lamp_lit_without_fuel() {
    let mut client = join(Server::Technic, "battery").await;
    let network = new_network(&mut client, "nofuel charged").await;

    wait_until(&mut client, "the station to run", |c| {
        read(c, network.station(), switching_station)
            .is_some_and(|s| s.status == StationStatus::Running)
    })
    .await;
    let station = client
        .technic()
        .switching_station(network.station())
        .unwrap();
    assert_eq!(station.reading, Some((0.0, 50.0)), "{station:?}");
    let generator = client.technic().generator(network.generator()).unwrap();
    assert!(
        !generator.burning && generator.fuel.is_none(),
        "{generator:?}"
    );

    let battery = client.technic().battery_box(network.battery_box()).unwrap();
    assert!(battery.supply > 0, "{battery:?}");
    let start = battery.charge;
    wait_until(&mut client, "the battery box to run down", |c| {
        read(c, network.battery_box(), battery_box).is_some_and(|b| b.charge < start)
    })
    .await;
    client.disconnect().await.unwrap();
}

impl Network {
    /// The machines stand on the cable from x+4: a grinder, an electric
    /// furnace, a compressor, an extractor and an alloy furnace.
    fn grinder(&self) -> V3s16 {
        self.at(4, 1, 0)
    }
}

/// How many of `name` the player has in their main list.
fn count_of(client: &TestClient, name: &str) -> u32 {
    client.session().inventory().list("main").map_or(0, |l| {
        l.items
            .iter()
            .filter(|i| i.name == name)
            .map(|i| u32::from(i.count))
            .sum()
    })
}

/// The slot of the player's main list holding `name`.
fn slot_of(client: &TestClient, name: &str) -> u32 {
    let list = client.session().inventory().list("main").unwrap();
    let slot = list.items.iter().position(|i| i.name == name).unwrap();
    u32::try_from(slot).unwrap()
}

/// Gives the player `count` of `item` and returns the slot they are in.
async fn give(client: &mut TestClient, item: &str, count: u32) -> u32 {
    client
        .send_command("giveme", &format!("{item} {count}"))
        .await
        .unwrap();
    wait_until(client, item, |c| count_of(c, item) == count).await;
    slot_of(client, item)
}

/// Builds a network with `options` and goes to stand by its machines.
async fn machines_network(client: &mut TestClient, options: &str) -> Network {
    let network = new_network(client, options).await;
    go_to(client, network.at(6, 0, 3)).await;
    let grinder = network.grinder();
    wait_until(client, "the grinder", |c| {
        read(c, grinder, machine).is_some()
    })
    .await;
    network
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_an_lv_grinder_grinds_what_is_put_in() {
    let mut client = join(Server::Technic, "grinder").await;
    let network = machines_network(&mut client, "charged").await;
    let pos = network.grinder();
    let grinder = client.technic().machine(pos).unwrap();
    assert_eq!(
        (grinder.tier, grinder.kind),
        (Tier::Lv, MachineKind::Grinder)
    );
    assert_eq!(grinder.input.len(), 1);
    assert_eq!(grinder.output.len(), 4);

    let from = give(&mut client, "default:cobble", 3).await;
    client.technic().put_in(pos, from, 3).await.unwrap();
    assert_eq!(count_of(&client, "default:cobble"), 0);
    wait_until(&mut client, "the grinder to work", |c| {
        read(c, pos, machine).is_some_and(|m| m.status == MachineStatus::Active && m.demand == 200)
    })
    .await;
    // 3 seconds each
    wait_until(&mut client, "the gravel", |c| {
        read(c, pos, machine).is_some_and(|m| {
            m.output
                .iter()
                .flatten()
                .any(|(n, c)| n == "default:gravel" && *c == 3)
        })
    })
    .await;
    wait_until(&mut client, "the grinder to stop", |c| {
        read(c, pos, machine).is_some_and(|m| m.status == MachineStatus::Idle && m.demand == 0)
    })
    .await;

    let grinder = client.technic().take_output(pos).await.unwrap();
    assert!(grinder.output.iter().all(Option::is_none), "{grinder:?}");
    assert_eq!(count_of(&client, "default:gravel"), 3);

    // an LV machine takes no upgrades
    let gravel = slot_of(&client, "default:gravel");
    let error = client
        .technic()
        .add_machine_upgrade(pos, gravel, 0)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_machine_without_power_says_so() {
    let mut client = join(Server::Technic, "unpowered").await;
    let network = machines_network(&mut client, "nofuel").await;
    let pos = network.grinder();
    let from = give(&mut client, "default:cobble", 1).await;
    client.technic().put_in(pos, from, 1).await.unwrap();
    wait_until(&mut client, "the grinder to want power", |c| {
        read(c, pos, machine)
            .is_some_and(|m| m.status == MachineStatus::Unpowered && m.demand == 200)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_battery_upgrade_lowers_an_mv_machines_demand() {
    let mut client = join(Server::Technic, "upgrade").await;
    let network = machines_network(&mut client, "mv charged").await;
    let pos = network.grinder();
    assert_eq!(client.technic().machine(pos).unwrap().tier, Tier::Mv);

    let from = give(&mut client, BATTERY, 1).await;
    let grinder = client
        .technic()
        .add_machine_upgrade(pos, from, 0)
        .await
        .unwrap();
    assert_eq!(grinder.upgrades, [Some(BATTERY.to_string()), None]);

    let from = give(&mut client, "default:cobble", 20).await;
    client.technic().put_in(pos, from, 20).await.unwrap();
    wait_until(&mut client, "the grinder to work", |c| {
        read(c, pos, machine).is_some_and(|m| m.status == MachineStatus::Active && m.demand == 450)
    })
    .await;
    let grinder = client
        .technic()
        .remove_machine_upgrade(pos, 0)
        .await
        .unwrap();
    assert_eq!(grinder.upgrades, [None, None]);
    assert_eq!(count_of(&client, BATTERY), 1);
    wait_until(&mut client, "the grinder's full demand", |c| {
        read(c, pos, machine).is_some_and(|m| m.status == MachineStatus::Active && m.demand == 600)
    })
    .await;
    client.disconnect().await.unwrap();
}

/// The charge of the first `name` in the player's main list.
fn charge_of(client: &TestClient, name: &str) -> Option<Charge> {
    let list = client.session().inventory().list("main")?;
    tool_charge(list.items.iter().find(|i| i.name == name)?)
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_battery_box_charges_a_tool_and_takes_a_tools_charge() {
    let mut client = join(Server::Technic, "tools").await;
    let network = new_network(&mut client, "charged").await;
    let pos = network.battery_box();

    // a new battery is empty; an LV box charges it 500 EU a second
    let from = give(&mut client, BATTERY, 1).await;
    assert!(charge_of(&client, BATTERY).unwrap().is_empty());
    let battery = client.technic().charge_tool(pos, from).await.unwrap();
    assert_eq!(
        battery.charging.as_ref().map(|t| t.name.as_str()),
        Some(BATTERY),
        "{battery:?}"
    );
    wait_until(&mut client, "the battery to charge", |c| {
        read(c, pos, battery_box)
            .and_then(|b| tool_charge(b.charging.as_ref()?))
            .is_some_and(Charge::is_full)
    })
    .await;
    let battery = client.technic().take_tools(pos).await.unwrap();
    assert!(battery.charging.is_none(), "{battery:?}");
    assert_eq!(
        charge_of(&client, BATTERY),
        Some(Charge {
            charge: 10_000,
            max: 10_000
        })
    );

    // and takes 800 EU a second from one it discharges
    let from = slot_of(&client, BATTERY);
    let battery = client.technic().discharge_tool(pos, from).await.unwrap();
    assert!(battery.discharging.is_some(), "{battery:?}");
    let start = battery.charge;
    wait_until(&mut client, "the battery to run down", |c| {
        read(c, pos, battery_box).is_some_and(|b| {
            b.charge > start
                && b.discharging
                    .as_ref()
                    .and_then(tool_charge)
                    .is_some_and(Charge::is_empty)
        })
    })
    .await;
    client.technic().take_tools(pos).await.unwrap();
    assert!(charge_of(&client, BATTERY).unwrap().is_empty());

    // a box charges only power tools
    let from = give(&mut client, "default:cobble", 1).await;
    let error = client.technic().charge_tool(pos, from).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

/// The drill in slot `slot` of the player's main list.
fn drill_in(client: &TestClient, slot: u32) -> Option<Drill> {
    let list = client.session().inventory().list("main")?;
    drill(list.items.get(slot as usize)?)
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_drills_mode_is_changed_by_sneaking_and_using_it() {
    let mut client = join(Server::Technic, "drill").await;
    let from = give(&mut client, "technic:mining_drill_mk3", 1).await;
    assert_eq!(
        drill_in(&client, from),
        Some(Drill {
            mark: 3,
            mode: None
        })
    );
    // from none through single, deep and wide to tall
    let drill = client
        .technic()
        .set_drill_mode(from, DrillMode::Tall)
        .await
        .unwrap();
    assert_eq!(drill.mode, Some(DrillMode::Tall));
    assert_eq!(drill_in(&client, from), Some(drill));
    // and on round past square to single
    for mode in [DrillMode::Square, DrillMode::Single] {
        let drill = client.technic().set_drill_mode(from, mode).await.unwrap();
        assert_eq!(drill.mode, Some(mode));
    }

    // a Mk2 drill has no square mode
    let mk2 = give(&mut client, "technic:mining_drill_mk2", 1).await;
    let error = client
        .technic()
        .set_drill_mode(mk2, DrillMode::Square)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

/// Gives the player a fully charged `tool` and returns its slot.
async fn give_charged(client: &mut TestClient, tool: &str) -> u32 {
    // wear 1 is full
    client
        .send_command("giveme", &format!("{tool} 1 1"))
        .await
        .unwrap();
    wait_until(client, tool, |c| count_of(c, tool) == 1).await;
    slot_of(client, tool)
}

/// Uses the prospector in `slot` on `pos` five times, looking down, and
/// gives what most of the answers say: one in fifty is wrong.
async fn prospect_down(client: &mut TestClient, slot: u32, pos: V3s16) -> Prospect {
    client.set_look(90.0, 0.0);
    let mut answers = Vec::new();
    for _ in 0..5 {
        answers.push(client.technic().prospect(slot, pos).await.unwrap());
    }
    let present = answers.iter().filter(|a| a.present).count() >= 3;
    Prospect {
        present,
        ..answers[0]
    }
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_prospector_finds_gold_below_but_not_beside_it() {
    let mut client = join(Server::Technic, "prospect").await;
    client.send_command("ft_prospect", "").await.unwrap();
    let at = reported(&mut client, "ferris_test: prospect at ").await;
    let offset = |dx: i16, dy: i16| V3s16 {
        x: at.x + dx,
        y: at.y + dy,
        ..at
    };
    go_to(&mut client, at).await;
    let gold = offset(2, 0);
    wait_until(&mut client, "the slab", |c| {
        node_at(c, gold).as_deref() == Some("default:goldblock")
    })
    .await;

    let slot = give_charged(&mut client, "technic:prospector").await;
    let set = client
        .technic()
        .set_prospector(slot, gold, 7, 3)
        .await
        .unwrap();
    assert_eq!(
        set,
        Prospector {
            target: Some("default:goldblock".to_string()),
            depth: 7,
            cross_section: 3
        }
    );

    // the gold is 3 nodes under the stone below the player
    let found = prospect_down(&mut client, slot, offset(0, -1)).await;
    assert_eq!(
        found,
        Prospect {
            present: true,
            cross_section: 3,
            depth: 7
        }
    );
    // 5 nodes along, the region 3 across misses it
    go_to(&mut client, offset(5, 0)).await;
    let found = prospect_down(&mut client, slot, offset(5, -1)).await;
    assert!(!found.present, "{found:?}");

    // each use took 7 × 8 × 3² EU, kept in wear: a step of wear is about
    // 4.6 EU of a prospector's, so technic rounds it a little each time
    let charge = charge_of(&client, "technic:prospector").unwrap();
    let used = 300_000 - charge.charge;
    assert!(used.abs_diff(10 * 504) <= 30, "{charge:?}");
    client.disconnect().await.unwrap();
}

/// The items of `chest`, the empty slots left out.
fn held(chest: &Chest) -> Vec<(&str, u16)> {
    chest
        .items
        .iter()
        .flatten()
        .map(|(name, count)| (name.as_str(), *count))
        .collect()
}

/// Has the test mod build a new row of chests (see `/ft_chests`), goes to
/// stand by it, and waits for its chests to be in sight. Gives its corner.
async fn chests_row(client: &mut TestClient) -> V3s16 {
    client.send_command("ft_chests", "").await.unwrap();
    let corner = reported(client, "ferris_test: chests at ").await;
    go_to(
        client,
        V3s16 {
            x: corner.x + 2,
            z: corner.z + 2,
            ..corner
        },
    )
    .await;
    let locked = V3s16 {
        x: corner.x + 5,
        ..corner
    };
    wait_until(client, "the chests", |c| read(c, locked, chest).is_some()).await;
    corner
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_chest_sorts_in_the_order_chosen_and_takes_a_label() {
    let mut client = join(Server::Technic, "chest").await;
    let iron = chests_row(&mut client).await;
    let chest = client.technic().chest(iron).unwrap();
    assert_eq!(
        (chest.material, chest.lock, chest.sort_mode, chest.autosort),
        (ChestMaterial::Iron, ChestLock::Open, SortMode::Item, None)
    );
    assert_eq!(chest.items.len(), 45);
    assert_eq!(
        held(&chest),
        [
            ("default:dirt", 5),
            ("default:stick", 30),
            ("default:cobble", 20),
            ("default:dirt", 3)
        ]
    );

    let chest = client
        .technic()
        .set_sort_mode(iron, SortMode::Quantity)
        .await
        .unwrap();
    assert_eq!(chest.sort_mode, SortMode::Quantity);
    let chest = client.technic().sort_chest(iron).await.unwrap();
    assert_eq!(
        chest.items[..4],
        [
            Some(("default:stick".to_string(), 30)),
            Some(("default:cobble".to_string(), 20)),
            Some(("default:dirt".to_string(), 8)),
            None
        ]
    );
    // round past the other three
    client
        .technic()
        .set_sort_mode(iron, SortMode::Item)
        .await
        .unwrap();
    let chest = client.technic().sort_chest(iron).await.unwrap();
    assert_eq!(
        held(&chest),
        [
            ("default:cobble", 20),
            ("default:dirt", 8),
            ("default:stick", 30)
        ]
    );
    // sorted already: nothing changes, and the client sees that
    let chest = client.technic().sort_chest(iron).await.unwrap();
    assert_eq!(held(&chest)[0], ("default:cobble", 20));

    let chest = client
        .technic()
        .set_chest_label(iron, "Odds and ends")
        .await
        .unwrap();
    assert_eq!(chest.label, "Odds and ends");

    // an iron chest does not sort itself
    let error = client.technic().set_autosort(iron, true).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );

    // the locked one is the player's, whose name starts with the tag
    let locked = V3s16 {
        x: iron.x + 5,
        ..iron
    };
    let chest = client.technic().chest(locked).unwrap();
    assert_eq!(chest.lock, ChestLock::Locked);
    let owner = chest.owner.unwrap();
    assert!(owner.starts_with("chest"), "{owner}");
    assert!(
        chest.label.ends_with(&format!("(owned by {owner})")),
        "{}",
        chest.label
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_copper_chest_set_to_sorts_itself_on_closing() {
    let mut client = join(Server::Technic, "autosort").await;
    let iron = chests_row(&mut client).await;
    let copper = V3s16 {
        x: iron.x + 1,
        ..iron
    };
    let chest = client.technic().set_autosort(copper, true).await.unwrap();
    assert_eq!(
        (chest.material, chest.autosort),
        (ChestMaterial::Copper, Some(true))
    );
    assert_eq!(held(&chest)[0], ("default:dirt", 5));
    let chest = client.technic().close_chest(copper).await.unwrap();
    assert_eq!(
        held(&chest),
        [
            ("default:cobble", 20),
            ("default:dirt", 8),
            ("default:stick", 30)
        ]
    );
    let chest = client.technic().set_autosort(copper, false).await.unwrap();
    assert_eq!(chest.autosort, Some(false));
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the technic server from docker/mods-test"]
async fn live_a_silver_chest_moves_items_at_a_press_and_a_gold_one_takes_a_color() {
    let mut client = join(Server::Technic, "quickmove").await;
    let iron = chests_row(&mut client).await;
    let along = |dx: i16| V3s16 {
        x: iron.x + dx,
        ..iron
    };
    let silver = along(2);
    give(&mut client, "default:dirt", 10).await;
    let chest = client
        .technic()
        .quick_move(silver, QuickMove::AllToChest)
        .await
        .unwrap();
    assert_eq!(chest.material, ChestMaterial::Silver);
    assert_eq!(held(&chest), [("default:dirt", 10)]);
    assert_eq!(count_of(&client, "default:dirt"), 0);

    // only what the chest has some of
    give(&mut client, "default:dirt", 3).await;
    give(&mut client, "default:stick", 5).await;
    let chest = client
        .technic()
        .quick_move(silver, QuickMove::MatchingToChest)
        .await
        .unwrap();
    assert_eq!(held(&chest), [("default:dirt", 13)]);
    assert_eq!(
        (
            count_of(&client, "default:dirt"),
            count_of(&client, "default:stick")
        ),
        (0, 5)
    );

    let chest = client
        .technic()
        .quick_move(silver, QuickMove::AllToPlayer)
        .await
        .unwrap();
    assert!(held(&chest).is_empty(), "{chest:?}");
    assert_eq!(count_of(&client, "default:dirt"), 13);
    // an iron chest has no such buttons
    let error = client
        .technic()
        .quick_move(iron, QuickMove::AllToChest)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );

    let gold = along(3);
    let chest = client
        .technic()
        .set_chest_color(gold, Some("dark_green"))
        .await
        .unwrap();
    assert_eq!(
        (chest.material, chest.color.as_deref()),
        (ChestMaterial::Gold, Some("dark_green"))
    );
    assert_eq!(
        node_at(&client, gold).as_deref(),
        Some("technic:gold_chest_dark_green")
    );
    let chest = client.technic().set_chest_color(gold, None).await.unwrap();
    assert_eq!(chest.color, None);
    let error = client
        .technic()
        .set_chest_color(silver, Some("red"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}
