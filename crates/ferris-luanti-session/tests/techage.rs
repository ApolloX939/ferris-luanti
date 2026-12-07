//! Integration tests against the `techage` test server from
//! `docker/mods-test`: Minetest Game with the whole techage modpack, in
//! survival.
//!
//! These are opt-in (`#[ignore]`):
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test techage -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_TECHAGE_SERVER` to override the address (default
//! `127.0.0.1:30021`). Only ever point it at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::time::Duration;

use ferris_luanti_proto::formspec::Element;
use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_session::client::build::{Facing, Step};
use ferris_luanti_session::client::pickup::dropped_items_near;
use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::mods::ModError;
use ferris_luanti_session::mods::techage::controllers::{MOVE_CONTROLLER, TURN_CONTROLLER};
use ferris_luanti_session::mods::techage::furnace::{self, furnace_on_grid};
use ferris_luanti_session::mods::techage::hydrogen::{self, hydrogen_line};
use ferris_luanti_session::mods::techage::iron_age::{
    BurnerState, GravelSieve, MeltingRecipe, coal_burner, gravel_sieve,
};
use ferris_luanti_session::mods::techage::liquids::{self, WATER_INLET, water_line};
use ferris_luanti_session::mods::techage::recipes::{AUTOCRAFTER_TA4, RECIPE_BLOCK, autocrafter};
use ferris_luanti_session::mods::techage::steam_age::{EnginePlan, steam_engine};
use ferris_luanti_session::mods::techage::ta2_power::{self, gearbox_branches};
use ferris_luanti_session::mods::techage::ta3_power::{self, power_grid, power_station};
use ferris_luanti_session::mods::techage::ta4_power::{
    self, LinkPlan, grid_link, laser_link, solar_plant, wind_turbine,
};
use ferris_luanti_session::mods::techage::ta4_storage::{self, thermal_storage};
use ferris_luanti_session::mods::techage::teleport::TELE_TUBE;
use ferris_luanti_session::mods::techage::{
    Machine, MachineState, PileState, charcoal_pile, machine, pile_state,
};
use ferris_luanti_session::session::{ChatLimits, Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

fn addr() -> String {
    std::env::var("FERRIS_LUANTI_TECHAGE_SERVER").unwrap_or_else(|_| "127.0.0.1:30021".to_string())
}

/// Joins the server under a name no earlier run used, and waits to be
/// placed.
async fn join(tag: &str) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    // the server's own rate (8 in 10 seconds), with room to spare: a
    // command over its limit is dropped
    config.chat = ChatLimits {
        burst: 4.0,
        per_second: 0.8,
        ..ChatLimits::default()
    };
    let mut client = Client::connect(addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the techage server; is docker/mods-test running?");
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

fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

/// The charcoal pile whose lighter is (or was) at `pos`.
fn pile_at(client: &TestClient, pos: V3s16) -> Option<PileState> {
    let name = node_at(client, pos)?;
    pile_state(&name, client.session().world().metadata(pos))
}

/// `at` moved by `dx`, `dy` and `dz`.
fn offset(at: V3s16, dx: i16, dy: i16, dz: i16) -> V3s16 {
    V3s16 {
        x: at.x + dx,
        y: at.y + dy,
        z: at.z + dz,
    }
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_techages_flames_hurt_and_its_oil_drowns() {
    let mut client = join("tahazard").await;
    client.send_command("ft_ta_hazards", "").await.unwrap();
    let corner = reported(&mut client, "ferris_test: techage hazards at ").await;
    go_to(&mut client, offset(corner, 4, 0, 4)).await;
    let oil = offset(corner, 2, 0, 2);
    wait_until(&mut client, "the hazards", |c| {
        node_at(c, oil).as_deref() == Some("techage:oil_source")
            && node_at(c, offset(corner, 7, 0, 0)).as_deref() == Some("techage:flame7")
    })
    .await;

    // flame n hurts 4 + n a second
    for n in 1..=7 {
        let hazard = client.session().hazard_at(offset(corner, n, 0, 0)).unwrap();
        assert_eq!(
            hazard.damage_per_second,
            4 + u32::from(n.unsigned_abs()),
            "flame{n}"
        );
    }
    let hazard = client.session().hazard_at(oil).unwrap();
    assert_eq!((hazard.damage_per_second, hazard.drowning), (0, 1));

    go_to(&mut client, offset(corner, 7, 0, 0)).await;
    wait_until(&mut client, "the damage", |c| {
        c.session().player().hp().is_some_and(|hp| hp < 20)
    })
    .await;
    client.disconnect().await.unwrap();
}

/// Reads the techage machine at `pos` from the map the client has.
fn read_machine(client: &TestClient, pos: V3s16) -> Option<Machine> {
    let name = node_at(client, pos)?;
    machine(pos, &name, client.session().world().metadata(pos)?)
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_machine_is_read_started_and_stopped() {
    let mut client = join("tamachine").await;
    client.send_command("ft_ta_machines", "").await.unwrap();
    let corner = reported(&mut client, "ferris_test: techage machines at ").await;
    go_to(&mut client, offset(corner, 1, 0, 3)).await;
    let ta3 = offset(corner, 2, 0, 0);
    wait_until(&mut client, "the machines", |c| {
        read_machine(c, corner).is_some() && read_machine(c, ta3).is_some()
    })
    .await;

    let grinder = client.techage().machine(corner).unwrap();
    assert_eq!(
        (grinder.age, grinder.number.as_deref(), grinder.state),
        (Some(2), None, Some(MachineState::Stopped)),
        "{grinder:?}"
    );
    assert_eq!(grinder.status, "stopped");
    assert_eq!(grinder.list("src").map(<[_]>::len), Some(9));
    assert_eq!(grinder.list("dst").map(<[_]>::len), Some(9));

    // nothing drives it
    let grinder = client.techage().start(corner).await.unwrap();
    assert_eq!(grinder.state, Some(MachineState::NoPower), "{grinder:?}");
    assert_eq!(grinder.status, "no power");
    let grinder = client.techage().stop(corner).await.unwrap();
    assert_eq!(grinder.state, Some(MachineState::Stopped), "{grinder:?}");

    // from TA3 on a machine has a number
    let grinder = client.techage().machine(ta3).unwrap();
    assert_eq!(grinder.age, Some(3));
    let number = grinder.number.unwrap();
    assert!(number.chars().all(|c| c.is_ascii_digit()), "{number}");
    client.disconnect().await.unwrap();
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

/// Gives the player `count` of `item` and returns the slot they are in.
async fn give(client: &mut TestClient, item: &str, count: u32) -> u32 {
    client
        .send_command("giveme", &format!("{item} {count}"))
        .await
        .unwrap();
    wait_until(client, item, |c| count_of(c, item) == count).await;
    let list = client.session().inventory().list("main").unwrap();
    let slot = list.items.iter().position(|i| i.name == item).unwrap();
    u32::try_from(slot).unwrap()
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_items_go_into_and_come_out_of_a_machine() {
    let mut client = join("taitems").await;
    client.send_command("ft_ta_machines", "").await.unwrap();
    let grinder = reported(&mut client, "ferris_test: techage machines at ").await;
    go_to(&mut client, offset(grinder, 1, 0, 3)).await;
    wait_until(&mut client, "the grinder", |c| {
        read_machine(c, grinder).is_some()
    })
    .await;

    let from = give(&mut client, "default:cobble", 12).await;
    let machine = client
        .techage()
        .put_in(grinder, "src", from, 5)
        .await
        .unwrap();
    assert_eq!(
        machine.list("src").unwrap()[0],
        Some(("default:cobble".to_string(), 5))
    );
    assert_eq!(count_of(&client, "default:cobble"), 7);
    // the same item goes on the same stack
    client
        .techage()
        .put_in(grinder, "src", from, 7)
        .await
        .unwrap();
    assert_eq!(count_of(&client, "default:cobble"), 0);

    let machine = client.techage().take_out(grinder, "src").await.unwrap();
    assert!(
        machine.list("src").unwrap().iter().all(Option::is_none),
        "{machine:?}"
    );
    assert_eq!(count_of(&client, "default:cobble"), 12);

    let error = client
        .techage()
        .take_out(grinder, "fuel")
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_and_lights_a_charcoal_pile() {
    let mut client = join("tapile").await;
    let corner = on_a_floor(&mut client, 0, 0).await;
    let lighter = offset(corner, 5, 1, 5);
    for (item, count) in [
        ("default:wood", 26),
        ("default:dirt", 98),
        ("techage:lighter", 1),
        ("fire:flint_and_steel", 1),
    ] {
        give(&mut client, item, count).await;
    }

    let plan = charcoal_pile(lighter, "default:wood");
    let state = client.techage().build_charcoal_pile(&plan).await.unwrap();
    assert!(
        matches!(state, PileState::Starting | PileState::Smoking),
        "{state:?}"
    );
    for step in plan.build.iter().chain(&plan.close) {
        let placed = node_at(&client, step.at);
        let expected = if step.at == lighter {
            "techage:lighter_burn"
        } else {
            step.item.as_str()
        };
        assert_eq!(placed.as_deref(), Some(expected), "{step:?}");
    }
    // techage finds it whole within 20 seconds
    wait_until(&mut client, "smoke", |c| {
        pile_at(c, lighter) == Some(PileState::Smoking)
    })
    .await;

    client
        .send_command(
            "ft_ta_hurry",
            &format!("{} {} {}", lighter.x, lighter.y, lighter.z),
        )
        .await
        .unwrap();
    wait_until(&mut client, "charcoal", |c| {
        node_at(c, lighter).as_deref() == Some("techage:charcoal")
    })
    .await;
    // the bottom layer of wood is charcoal, the rest is gone, and the dirt
    // under it has ash on it
    for dx in -1..=1 {
        for dz in -1..=1 {
            assert_eq!(
                node_at(&client, offset(lighter, dx, 0, dz)).as_deref(),
                Some("techage:charcoal")
            );
            for dy in 1..=2 {
                assert_eq!(
                    node_at(&client, offset(lighter, dx, dy, dz)).as_deref(),
                    Some("air")
                );
            }
            assert_eq!(
                node_at(&client, offset(lighter, dx, -1, dz)).as_deref(),
                Some("techage:dirt_with_ash")
            );
        }
    }
    assert_eq!(
        client.techage().charcoal_pile(lighter),
        Some(PileState::Charcoal)
    );
}

/// Makes an empty floor, stands the player at (dx, 0, dz) on it, and
/// returns its corner.
async fn on_a_floor(client: &mut TestClient, dx: i16, dz: i16) -> V3s16 {
    client.send_command("ft_ta_floor", "").await.unwrap();
    let corner = reported(client, "ferris_test: techage floor at ").await;
    go_to(client, offset(corner, dx, 0, dz)).await;
    wait_until(client, "the floor", |c| {
        node_at(c, offset(corner, 10, -1, 10)).as_deref() == Some("default:stone")
            && node_at(c, offset(corner, 5, 5, 5)).as_deref() == Some("air")
    })
    .await;
    corner
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_melting_pots_recipes_are_read_from_its_guide() {
    let mut client = join("taguide").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    give(&mut client, "techage:meltingpot", 1).await;
    let pot = offset(corner, 4, 0, 2);
    client
        .build(&[Step::new(pot, "techage:meltingpot")], &[])
        .await
        .unwrap();
    let read = client.techage().melting_pot(pot).unwrap();
    assert_eq!((read.active, read.heat), (false, 0));
    assert_eq!((read.src.len(), read.dst.len()), (4, 4));

    let recipes = client.techage().melting_recipes(pot).await.unwrap();
    assert!(recipes.len() >= 2, "{recipes:?}");
    assert!(
        recipes.contains(&MeltingRecipe {
            inputs: vec!["default:iron_lump".into()],
            output: "techage:iron_ingot".into(),
            count: 1,
            heat: 5,
            time: 3,
        }),
        "{recipes:?}"
    );
    assert!(
        recipes.contains(&MeltingRecipe {
            inputs: vec!["default:cobble".into()],
            output: "default:obsidian".into(),
            count: 1,
            heat: 10,
            time: 8,
        }),
        "{recipes:?}"
    );
    // back on the inventory tab
    let form = client.session().node_formspec(pot).unwrap();
    assert!(
        form.formspec()
            .elements
            .iter()
            .any(|e| matches!(e, Element::TabHeader { current: 1, .. })),
        "{form:?}"
    );
    assert_eq!(client.techage().melting_pot(pot).unwrap().src.len(), 4);
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_coal_burner_and_melts_iron() {
    let mut client = join("taburner").await;
    let corner = on_a_floor(&mut client, 1, 5).await;
    let plan = coal_burner(offset(corner, 5, 1, 2), 5);
    for (item, count) in [
        ("default:cobble", 71),
        ("techage:charcoal", 5),
        ("techage:lighter", 1),
        ("fire:flint_and_steel", 1),
        ("techage:meltingpot", 1),
        ("default:iron_lump", 3),
    ] {
        give(&mut client, item, count).await;
    }

    let state = client.techage().build_coal_burner(&plan).await.unwrap();
    assert_eq!(state, BurnerState::Burning);
    for step in &plan.build {
        let expected = if step.at == plan.lighter {
            "techage:coal_lighter_burn"
        } else if step.item == "techage:charcoal" {
            "techage:charcoal_burn"
        } else {
            step.item.as_str()
        };
        // the charcoal starts burning with the lighter
        wait_until(&mut client, expected, |c| {
            node_at(c, step.at).as_deref() == Some(expected)
        })
        .await;
    }
    assert_eq!(node_at(&client, plan.hole()).as_deref(), Some("air"));

    let pot = client.techage().set_melting_pot(&plan).await.unwrap();
    assert_eq!(pot.pos, plan.pot);
    // the flame under it is the burner's heat, which the pot shows within
    // a burner cycle (5 seconds)
    let pot = client
        .techage()
        .wait_for_pot(plan.pot, Duration::from_secs(10), |p| p.heat == 5)
        .await
        .unwrap();
    assert!(!pot.active);

    let from = u32::try_from(
        client
            .session()
            .inventory()
            .list("main")
            .unwrap()
            .items
            .iter()
            .position(|s| s.name == "default:iron_lump")
            .unwrap(),
    )
    .unwrap();
    let pot = client
        .techage()
        .put_in_pot(plan.pot, from, 3)
        .await
        .unwrap();
    assert_eq!(pot.src[0], Some(("default:iron_lump".to_string(), 3)));
    // 3 seconds a lump
    let pot = client
        .techage()
        .wait_for_pot(plan.pot, Duration::from_secs(20), |p| {
            p.dst[0] == Some(("techage:iron_ingot".to_string(), 3))
        })
        .await
        .unwrap();
    assert!(pot.src.iter().all(Option::is_none), "{pot:?}");
    client.techage().take_from_pot(plan.pot).await.unwrap();
    wait_until(&mut client, "the ingots", |c| {
        count_of(c, "techage:iron_ingot") == 3
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_hammer_smashes_stone_and_a_sieve_sieves_gravel() {
    let mut client = join("tasieve").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    for (item, count) in [
        ("default:cobble", 1),
        ("techage:hammer_steel", 1),
        ("techage:sieve3", 1),
        ("default:gravel", 2),
    ] {
        give(&mut client, item, count).await;
    }

    // the hammer turns the cobble to gravel where it is, and the player
    // keeps no cobble
    let stone = offset(corner, 4, 0, 2);
    client
        .build(&[Step::new(stone, "default:cobble")], &[])
        .await
        .unwrap();
    let smashed = client.techage().smash(stone).await.unwrap();
    assert_eq!(smashed, "default:gravel");
    idle(&mut client, Duration::from_secs(1)).await;
    assert_eq!(count_of(&client, "default:cobble"), 0);

    let at = offset(corner, 6, 0, 4);
    client
        .build(&[Step::new(at, "techage:sieve3")], &[])
        .await
        .unwrap();
    assert!(client.techage().gravel_sieve(at).unwrap().is_idle());
    for _ in 0..2 {
        let sieve = client.techage().sieve(at, "default:gravel").await.unwrap();
        assert!(!sieve.is_idle());
    }
    assert_eq!(count_of(&client, "default:gravel"), 0);

    // each gravel gives one thing: gravel, sieved gravel or an ore
    let near = V3f {
        x: f32::from(at.x),
        y: f32::from(at.y),
        z: f32::from(at.z),
    };
    let sieved = |c: &TestClient| {
        dropped_items_near(c.session().world(), near, 1.5)
            .iter()
            .map(|i| u32::from(i.count))
            .sum::<u32>()
    };
    wait_until(&mut client, "what is sieved", |c| {
        sieved(c) == 2 && sieve_at(c, at).is_some_and(|s| s.is_idle())
    })
    .await;
    let items = dropped_items_near(client.session().world(), near, 1.5);
    let before: u32 = items.iter().map(|i| count_of(&client, &i.name)).sum();
    for item in &items {
        client.pick_up(item, &HashSet::new()).await.unwrap();
    }
    wait_until(&mut client, "the sieved items", |c| {
        items.iter().map(|i| count_of(c, &i.name)).sum::<u32>() == before + 2
    })
    .await;
}

/// The gravel sieve at `pos`.
fn sieve_at(client: &TestClient, pos: V3s16) -> Option<GravelSieve> {
    let name = node_at(client, pos)?;
    gravel_sieve(pos, &name, client.session().world().metadata(pos)?)
}

/// Reads events for `time`.
async fn idle(client: &mut TestClient, time: Duration) {
    let _ = timeout(time, async {
        loop {
            client.next_event().await.unwrap().unwrap();
        }
    })
    .await;
}

/// The slot of `item` in the player's main list.
fn slot_of(client: &TestClient, item: &str) -> u32 {
    let list = client.session().inventory().list("main").unwrap();
    u32::try_from(list.items.iter().position(|s| s.name == item).unwrap()).unwrap()
}

/// Fills the boiler of the engine built to `plan` with 2 buckets of water,
/// puts `coal` coal in its firebox, waits for steam and starts the flywheel.
async fn start_steam_engine(client: &mut TestClient, plan: &EnginePlan, coal: u16) {
    let boiler = client.techage().fill_boiler(plan.boiler, 2).await.unwrap();
    assert_eq!(boiler.water, 2);
    assert_eq!(count_of(client, "bucket:bucket_empty"), 2);
    let from = slot_of(client, "default:coal_lump");
    let firebox = client
        .techage()
        .fuel_firebox(plan.firebox, from, coal)
        .await
        .unwrap();
    assert_eq!(
        firebox.fuel.map(|(n, _)| n).as_deref(),
        Some("default:coal_lump")
    );

    heat_boiler(client, plan.boiler).await;
    assert!(client.techage().firebox(plan.firebox).unwrap().burning);

    let flywheel = client.techage().start(plan.flywheel).await.unwrap();
    assert_eq!(flywheel.state, Some(MachineState::Running));
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_steam_engine_that_drives_a_grinder() {
    let mut client = join("tasteam").await;
    let corner = on_a_floor(&mut client, 1, 1).await;
    let plan = steam_engine(offset(corner, 1, 0, 4), 2, "techage:ta2_grinder_pas");
    for (item, count) in [
        ("techage:firebox", 1),
        ("techage:boiler1", 1),
        ("techage:boiler2", 1),
        ("techage:cylinder", 1),
        ("techage:flywheel", 1),
        ("techage:steam_pipeS", 6),
        ("techage:axle", 2),
        ("techage:ta2_grinder_pas", 1),
        ("bucket:bucket_water", 2),
        ("default:coal_lump", 5),
        ("default:cobble", 3),
    ] {
        give(&mut client, item, count).await;
    }

    client.techage().build_steam_engine(&plan).await.unwrap();
    for step in &plan.build {
        let placed = node_at(&client, step.at).unwrap();
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }

    start_steam_engine(&mut client, &plan, 5).await;
    // the grinder finds the axles' power within a few cycles
    client.techage().start(plan.machine).await.unwrap();
    let grinder = client
        .techage()
        .wait_for_machine(plan.machine, Duration::from_secs(20), |m| {
            matches!(m.state, Some(MachineState::Running | MachineState::Standby))
        })
        .await;
    assert!(
        grinder.is_ok(),
        "{:?}",
        client.techage().machine(plan.machine)
    );
    let cobble = slot_of(&client, "default:cobble");
    client
        .techage()
        .put_in(plan.machine, "src", cobble, 3)
        .await
        .unwrap();
    let gravel = |m: &Machine| {
        m.list("dst").map_or(0, |l| {
            l.iter()
                .flatten()
                .filter(|(n, _)| n == "default:gravel")
                .map(|(_, c)| *c)
                .sum::<u16>()
        })
    };
    client
        .techage()
        .wait_for_machine(plan.machine, Duration::from_secs(60), |m| gravel(m) == 3)
        .await
        .unwrap();

    // the flywheel's form shows what it gives
    client.techage().watch(plan.flywheel).await.unwrap();
    let flywheel = client
        .techage()
        .wait_for_machine(plan.flywheel, Duration::from_secs(10), |m| {
            m.power.is_some_and(|p| p.max == 25)
        })
        .await
        .unwrap();
    assert_eq!(flywheel.state, Some(MachineState::Running));
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_generator_and_a_winch_on_a_gearbox() {
    let mut client = join("tapower").await;
    let corner = on_a_floor(&mut client, 9, 9).await;
    let engine = steam_engine(offset(corner, 1, 0, 5), 1, ta2_power::GEARBOX);
    let branches = gearbox_branches(engine.machine);
    for (item, count) in [
        ("techage:firebox", 1),
        ("techage:boiler1", 1),
        ("techage:boiler2", 1),
        ("techage:cylinder", 1),
        ("techage:flywheel", 1),
        ("techage:steam_pipeS", 6),
        ("techage:axle", 5),
        (ta2_power::GEARBOX, 1),
        (ta2_power::GENERATOR, 1),
        (ta2_power::CABLE, 1),
        (ta2_power::LAMP, 1),
        (ta2_power::WEIGHT_CHEST, 1),
        (ta2_power::CLUTCH, 1),
        (ta2_power::WINCH, 1),
        ("bucket:bucket_water", 2),
        ("default:coal_lump", 10),
        ("default:cobble", 33),
    ] {
        give(&mut client, item, count).await;
    }

    client.techage().build_steam_engine(&engine).await.unwrap();
    client
        .techage()
        .build_gearbox_branches(&branches)
        .await
        .unwrap();
    for step in engine.build.iter().chain(&branches.build) {
        let placed = node_at(&client, step.at).unwrap();
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }
    let cobble = slot_of(&client, "default:cobble");
    let chest = client
        .techage()
        .load_weight_chest(branches.chest, cobble, 33)
        .await
        .unwrap();
    assert_eq!(chest.load(), 33);

    start_steam_engine(&mut client, &engine, 10).await;
    wait_until(&mut client, "the gearbox and generator to turn", |c| {
        let on = |at| node_at(c, at).as_deref().and_then(ta2_power::is_on);
        on(branches.gearbox) == Some(true) && on(branches.generator) == Some(true)
    })
    .await;
    // the generator gives power once its buffer has filled
    let mut tries = 0;
    while let Err(e) = client.techage().switch(branches.lamp, true).await {
        tries += 1;
        assert!(tries < 5, "the lamp stays off: {e:?}");
    }

    // the clutch is parted, so the winch has no power to lift the chest
    assert!(client.techage().weight_chest(branches.chest).is_some());
    client
        .techage()
        .switch(branches.clutch, true)
        .await
        .unwrap();
    wait_until(&mut client, "the winch to lift the chest", |c| {
        node_at(c, branches.chest).as_deref() == Some("air")
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_power_station_with_a_grid() {
    let mut client = join("tastation").await;
    let corner = on_a_floor(&mut client, 9, 9).await;
    let station = power_station(offset(corner, 2, 0, 5));
    let grid = power_grid(station.generator);
    for (item, count) in [
        (ta3_power::FIREBOX, 1),
        (ta3_power::BOILER_BASE, 1),
        (ta3_power::BOILER_TOP, 1),
        (ta3_power::TURBINE, 1),
        (ta3_power::GENERATOR, 1),
        (ta3_power::COOLER, 1),
        ("techage:steam_pipeS", 16),
        (ta2_power::CABLE, 4),
        (ta3_power::JUNCTION_BOX, 1),
        (ta3_power::ACCU_BOX, 1),
        (ta3_power::POWER_TERMINAL, 1),
        (ta2_power::LAMP, 1),
        ("bucket:bucket_water", 2),
        ("default:coal_lump", 10),
    ] {
        give(&mut client, item, count).await;
    }

    client
        .techage()
        .build_power_station(&station)
        .await
        .unwrap();
    client.techage().build_power_grid(&grid).await.unwrap();
    for step in station.build.iter().chain(&grid.build) {
        let placed = node_at(&client, step.at).unwrap();
        // pipes and cables bend, junction boxes count what they join
        let expected = step
            .item
            .trim_end_matches(|c: char| c == 'S' || c.is_ascii_digit());
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }
    assert_eq!(
        node_at(&client, station.firehole).as_deref(),
        Some(ta3_power::FIREHOLE)
    );

    let boiler = client
        .techage()
        .fill_boiler(station.boiler, 2)
        .await
        .unwrap();
    assert_eq!(boiler.water, 2);
    let coal = slot_of(&client, "default:coal_lump");
    client
        .techage()
        .fuel_coal_firebox(station.firebox, coal, 10)
        .await
        .unwrap();
    wait_until(&mut client, "the fire", |c| {
        node_at(c, station.firehole).as_deref() == Some(ta3_power::FIREHOLE_ON)
    })
    .await;
    heat_boiler(&mut client, station.boiler).await;

    // the generator starts once the boiler's steam reaches it
    let generator = client.techage().start(station.generator).await.unwrap();
    assert_eq!(generator.state, Some(MachineState::Running));
    let accu = client.techage().start(grid.accu).await.unwrap();
    assert_eq!(accu.state, Some(MachineState::Running));
    let mut tries = 0;
    while let Err(e) = client.techage().switch(grid.lamp, true).await {
        tries += 1;
        assert!(tries < 5, "the lamp stays off: {e:?}");
    }

    client.techage().watch(grid.terminal).await.unwrap();
    wait_until(&mut client, "the terminal to show the network", |c| {
        let reader = ta3_power::power_terminal;
        let Some(name) = node_at(c, grid.terminal) else {
            return false;
        };
        c.session()
            .world()
            .metadata(grid.terminal)
            .and_then(|m| reader(grid.terminal, &name, m))
            .is_some_and(|n| n.generators.max == 80 && n.consumers.current > 0)
    })
    .await;
    let network = client.techage().power_terminal(grid.terminal).unwrap();
    // the terminal counts itself as a consumer, beside the lamp
    assert_eq!(
        (
            network.generator_count,
            network.consumer_count,
            network.storage_count
        ),
        (1, 2, 1)
    );

    client.techage().watch(grid.accu).await.unwrap();
    let storage = client.techage().accu_box(grid.accu).unwrap();
    assert_eq!(storage.capacity, 3);
}

/// Waits, with the boiler at `boiler` open, until it is hotter than 80
/// degrees, so it makes steam.
async fn heat_boiler(client: &mut TestClient, boiler: V3s16) {
    // the water heats 10 degrees every 4 seconds
    client.techage().watch(boiler).await.unwrap();
    timeout(Duration::from_secs(60), async {
        while client
            .techage()
            .boiler(boiler)
            .is_none_or(|b| b.temperature < 90)
        {
            client.next_event().await.unwrap().unwrap();
        }
    })
    .await
    .expect("the boiler heats up");
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_solar_plant_that_lights_a_lamp() {
    let mut client = join("tasolar").await;
    let corner = on_a_floor(&mut client, 9, 9).await;
    client.send_command("ft_ta_time", "12").await.unwrap();
    let plan = solar_plant(offset(corner, 1, 0, 5), 3);
    for (item, count) in [
        (ta4_power::SOLAR_CARRIER, 3),
        (ta4_power::SOLAR_MODULE, 6),
        (ta4_power::LOW_POWER_CABLE, 2),
        (ta4_power::INVERTER, 1),
        (ta2_power::CABLE, 1),
        (ta2_power::LAMP, 1),
    ] {
        give(&mut client, item, count).await;
    }

    client.techage().build_solar_plant(&plan).await.unwrap();
    for step in &plan.build {
        let placed = node_at(&client, step.at).unwrap();
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }

    // opening the inverter's form measures the solar power
    client.techage().watch(plan.inverter).await.unwrap();
    wait_until(&mut client, "the inverter to have solar power", |c| {
        let Some(name) = node_at(c, plan.inverter) else {
            return false;
        };
        c.session()
            .world()
            .metadata(plan.inverter)
            .and_then(|m| ta4_power::inverter(plan.inverter, &name, m))
            .is_some_and(|i| i.dc.current > 0)
    })
    .await;
    let inverter = client.techage().start(plan.inverter).await.unwrap();
    assert_eq!(inverter.state, Some(MachineState::Running));
    let mut tries = 0;
    while let Err(e) = client.techage().switch(plan.lamp, true).await {
        tries += 1;
        assert!(
            tries < 5,
            "the lamp stays off: {e:?} {:?}",
            client.techage().inverter(plan.inverter)
        );
    }
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_wind_turbine_at_sea() {
    let mut client = join("tawind").await;
    client.send_command("ft_ta_ocean", "").await.unwrap();
    let middle = reported(&mut client, "ferris_test: ocean at ").await;
    // the platform's top is at y = 1, so the player stands at y = 2
    let floor = offset(middle, 0, 1, 0);
    go_to(&mut client, offset(floor, -1, 0, 1)).await;
    wait_until(&mut client, "the sea", |c| {
        node_at(c, offset(middle, 4, 0, 4)).as_deref() == Some("default:water_source")
            && node_at(c, floor).as_deref() == Some("air")
    })
    .await;
    client.send_command("ft_ta_time", "6").await.unwrap();
    let plan = wind_turbine(offset(floor, -1, 0, 0));
    for (item, count) in [
        (ta2_power::CABLE, 3),
        (ta4_power::ROTOR, 1),
        (ta4_power::NACELLE, 1),
        (ta4_power::SIGNAL_LAMP, 1),
        (ta2_power::LAMP, 1),
    ] {
        give(&mut client, item, count).await;
    }

    client.techage().build_wind_turbine(&plan).await.unwrap();
    for step in &plan.build {
        let placed = node_at(&client, step.at).unwrap();
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }
    let rotor = client.techage().start(plan.rotor).await.unwrap();
    assert_eq!(rotor.state, Some(MachineState::Running), "{rotor:?}");
    let mut tries = 0;
    while let Err(e) = client.techage().switch(plan.lamp, true).await {
        tries += 1;
        assert!(tries < 5, "the lamp stays off: {e:?}");
    }
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_builds_a_thermal_storage() {
    let mut client = join("tathermal").await;
    let corner = on_a_floor(&mut client, 9, 9).await;
    let plan = thermal_storage(offset(corner, 2, 0, 4));
    for (item, count) in [
        (ta4_storage::CONCRETE, 96),
        (ta4_storage::GRAVEL, 27),
        (ta4_storage::INLET, 2),
        (ta4_storage::PIPE, 20),
        (ta4_storage::EXCHANGER_BOTTOM, 1),
        (ta4_storage::EXCHANGER_MIDDLE, 1),
        (ta4_storage::EXCHANGER_TOP, 1),
        (ta4_storage::TURBINE, 1),
        (ta4_storage::GENERATOR, 1),
        (ta2_power::CABLE, 6),
    ] {
        give(&mut client, item, count).await;
    }

    client.techage().build_thermal_storage(&plan).await.unwrap();
    let steps = plan
        .shell
        .iter()
        .chain(&plan.fill)
        .chain(&plan.close)
        .chain(&plan.rest);
    for step in steps {
        let placed = node_at(&client, step.at).unwrap();
        // pipes and cables bend
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }

    // the exchanger checks the shell, the gravel and the pipes when it starts
    client.techage().watch(plan.exchanger).await.unwrap();
    let exchanger = client.techage().start(plan.exchanger).await.unwrap();
    assert_eq!(
        exchanger.state,
        Some(MachineState::Running),
        "{exchanger:?}"
    );
    let storage = client.techage().exchanger(plan.exchanger).unwrap();
    assert!(storage.capacity >= 22, "{storage:?}");
}

/// Builds a solar plant with `units` units on the floor at `corner` (with
/// no lamp), starts its inverter, and builds the second grid `link` plans
/// beyond it. Returns the plan.
async fn solar_then_link(
    client: &mut TestClient,
    corner: V3s16,
    first_x: i16,
    units: u8,
    link: impl Fn(V3s16) -> LinkPlan,
    extra: &[(&str, u32)],
) -> LinkPlan {
    client.send_command("ft_ta_time", "12").await.unwrap();
    let plan = solar_plant(offset(corner, first_x, 0, 5), units);
    let end = plan.build[plan.build.len() - 2].at;
    let link = link(end);
    for (item, count) in [
        (ta4_power::SOLAR_CARRIER, u32::from(units)),
        (ta4_power::SOLAR_MODULE, u32::from(units) * 2),
        (ta4_power::LOW_POWER_CABLE, 2),
        (ta4_power::INVERTER, 1),
        (ta2_power::CABLE, 2),
        (ta2_power::LAMP, 1),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        give(client, item, count).await;
    }
    client
        .build(&plan.build[..plan.build.len() - 1], &[])
        .await
        .unwrap();
    client.techage().watch(plan.inverter).await.unwrap();
    wait_until(client, "the inverter to have solar power", |c| {
        let Some(name) = node_at(c, plan.inverter) else {
            return false;
        };
        c.session()
            .world()
            .metadata(plan.inverter)
            .and_then(|m| ta4_power::inverter(plan.inverter, &name, m))
            .is_some_and(|i| i.dc.current > 0)
    })
    .await;
    client.techage().start(plan.inverter).await.unwrap();
    client.build(&link.build, &[]).await.unwrap();
    link
}

/// Switches the lamp at `lamp` on, trying again while the power has not
/// come through yet.
async fn light_lamp(client: &mut TestClient, lamp: V3s16) {
    let mut tries = 0;
    while let Err(e) = client.techage().switch(lamp, true).await {
        tries += 1;
        assert!(tries < 8, "the lamp stays off: {e:?}");
    }
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_transformer_and_a_meter_join_two_grids() {
    for (tag, device) in [
        ("tatrans", ta4_power::TRANSFORMER),
        ("tameter", ta4_power::ELECTRIC_METER),
    ] {
        let mut client = join(tag).await;
        let corner = on_a_floor(&mut client, 9, 9).await;
        let link = solar_then_link(
            &mut client,
            corner,
            1,
            3,
            |end| grid_link(end, device),
            &[(device, 1)],
        )
        .await;
        let running = client.techage().start(link.device).await.unwrap();
        assert_eq!(running.state, Some(MachineState::Running), "{device}");
        light_lamp(&mut client, link.lamp).await;
        client.techage().watch(link.device).await.unwrap();
        assert!(
            client.techage().link_power(link.device).is_some(),
            "{device}"
        );
    }
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_laser_joins_two_grids() {
    let mut client = join("talaser").await;
    let corner = on_a_floor(&mut client, 9, 9).await;
    let link = solar_then_link(
        &mut client,
        corner,
        1,
        1,
        |end| laser_link(end, 2),
        &[
            (ta4_power::LASER_EMITTER, 1),
            (ta4_power::LASER_RECEIVER, 1),
        ],
    )
    .await;
    light_lamp(&mut client, link.lamp).await;
}

/// Makes a sea with a stone platform in it, stands on the platform, and
/// gives the platform's middle, one up.
async fn sea(client: &mut TestClient) -> V3s16 {
    client.send_command("ft_ta_ocean", "").await.unwrap();
    let middle = reported(client, "ferris_test: ocean at ").await;
    let floor = offset(middle, 0, 1, 0);
    go_to(client, offset(floor, 0, 0, 2)).await;
    wait_until(client, "the sea", |c| {
        node_at(c, offset(middle, 14, 0, 4)).as_deref() == Some("default:water_source")
            && node_at(c, offset(middle, 13, -1, 0)).as_deref() == Some("default:water_source")
            && node_at(c, floor).as_deref() == Some("air")
    })
    .await;
    floor
}

/// Makes a sea, stands the player on its platform, and builds a wind
/// turbine there (with no lamp) that gives power to a line of cable along
/// +x, with `cables` more cables in it than the turbine's own, and starts
/// it. `extra` is given to the player too. Returns the end of the cable and
/// where the turbine's rotor is.
async fn wind_power(client: &mut TestClient, cables: u32, extra: &[(&str, u32)]) -> (V3s16, V3s16) {
    let floor = sea(client).await;
    client.send_command("ft_ta_time", "6").await.unwrap();
    let turbine = wind_turbine(offset(floor, -6, 0, 0));
    for (item, count) in [
        (ta2_power::CABLE, 3 + cables),
        (ta4_power::ROTOR, 1),
        (ta4_power::NACELLE, 1),
        (ta4_power::SIGNAL_LAMP, 1),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        give(client, item, count).await;
    }
    let steps = &turbine.build[..turbine.build.len() - 1];
    client.build(steps, &[]).await.unwrap();
    // the signal lamp flashes, so it is on or off
    let rotor = client.techage().start(turbine.rotor).await.unwrap();
    assert_eq!(rotor.state, Some(MachineState::Running), "{rotor:?}");
    (steps[steps.len() - 1].at, turbine.rotor)
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_the_player_makes_hydrogen_and_gets_power_from_it() {
    let mut client = join("tahydrogen").await;
    let (end, _) = wind_power(&mut client, 0, &[]).await;
    let line = hydrogen_line(end);
    for (item, count) in [
        (hydrogen::ELECTROLYZER, 1),
        (ta4_storage::PIPE, 2),
        (ta2_power::PUMP, 1),
        (hydrogen::FUEL_CELL, 1),
        (ta2_power::CABLE, 1),
        (ta2_power::LAMP, 1),
    ] {
        give(&mut client, item, count).await;
    }
    client.techage().build_hydrogen_line(&line).await.unwrap();
    for step in &line.build {
        let placed = node_at(&client, step.at).unwrap();
        let expected = step.item.trim_end_matches('S');
        assert!(placed.starts_with(expected), "{step:?} {placed}");
    }

    let electrolyzer = client.techage().start(line.electrolyzer).await.unwrap();
    assert_eq!(
        electrolyzer.state,
        Some(MachineState::Running),
        "{electrolyzer:?}"
    );
    // 80 units of power make one hydrogen
    wait_until(&mut client, "the electrolyzer to make hydrogen", |c| {
        let Some(name) = node_at(c, line.electrolyzer) else {
            return false;
        };
        c.session()
            .world()
            .metadata(line.electrolyzer)
            .and_then(|m| hydrogen::hydrogen_tank(line.electrolyzer, &name, m))
            .is_some_and(|t| t.hydrogen > 0)
    })
    .await;

    client.techage().switch(line.pump, true).await.unwrap();
    client.techage().watch(line.fuel_cell).await.unwrap();
    wait_until(&mut client, "hydrogen to reach the fuel cell", |c| {
        let Some(name) = node_at(c, line.fuel_cell) else {
            return false;
        };
        c.session()
            .world()
            .metadata(line.fuel_cell)
            .and_then(|m| hydrogen::hydrogen_tank(line.fuel_cell, &name, m))
            .is_some_and(|t| t.hydrogen > 0)
    })
    .await;
    let cell = client.techage().start(line.fuel_cell).await.unwrap();
    assert_eq!(cell.state, Some(MachineState::Running), "{cell:?}");
    light_lamp(&mut client, line.lamp).await;
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_ta4_grinder_runs_on_wind_power() {
    let mut client = join("tagrinder4").await;
    let (end, _) = wind_power(
        &mut client,
        0,
        &[("techage:ta4_grinder_pas", 1), ("default:cobble", 2)],
    )
    .await;
    let grinder = V3s16 {
        x: end.x + 1,
        ..end
    };
    client
        .build(
            &[Step::new(grinder, "techage:ta4_grinder_pas").facing(Facing::PlusX)],
            &[],
        )
        .await
        .unwrap();
    client.techage().start(grinder).await.unwrap();
    let running = client
        .techage()
        .wait_for_machine(grinder, Duration::from_secs(30), |m| {
            matches!(m.state, Some(MachineState::Running | MachineState::Standby))
        })
        .await;
    assert!(running.is_ok(), "{:?}", client.techage().machine(grinder));
    let cobble = slot_of(&client, "default:cobble");
    client
        .techage()
        .put_in(grinder, "src", cobble, 2)
        .await
        .unwrap();
    client
        .techage()
        .wait_for_machine(grinder, Duration::from_secs(60), |m| {
            m.list("dst")
                .is_some_and(|l| l.iter().flatten().any(|(n, _)| n == "default:gravel"))
        })
        .await
        .unwrap();
}

/// Gives the player `points` experience points, and waits for the test
/// mod to say so.
async fn expoints(client: &mut TestClient, points: u32) {
    client
        .send_command("ft_ta_expoints", &points.to_string())
        .await
        .unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if let Event::Chat { message, .. } = event
                && message.starts_with("ferris_test: experience points set")
            {
                return;
            }
        }
    })
    .await
    .expect("no word of the experience points");
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_two_teleport_blocks_are_paired_by_name() {
    let mut client = join("tatele").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    give(&mut client, TELE_TUBE, 2).await;
    let (near, far) = (offset(corner, 3, 0, 5), offset(corner, 7, 0, 5));
    client
        .build(
            &[
                Step::new(near, TELE_TUBE).facing(Facing::PlusZ),
                Step::new(far, TELE_TUBE).facing(Facing::PlusZ),
            ],
            &[],
        )
        .await
        .unwrap();
    let block = client.techage().teleport(near).unwrap();
    assert_eq!((block.peer, block.name.as_deref()), (None, None));
    // without the experience points the pairing says no
    client
        .techage()
        .offer_teleport(far, "far")
        .await
        .unwrap_err();
    expoints(&mut client, 30).await;
    let server = client.techage().offer_teleport(far, "far").await.unwrap();
    assert_eq!(server.name.as_deref(), Some("far"));
    let paired = client
        .techage()
        .connect_teleport(near, "far")
        .await
        .unwrap();
    assert_eq!(paired.peer, Some(far));
    let other = client
        .techage()
        .wait_for_teleport(far, |t| t.peer.is_some())
        .await
        .unwrap();
    assert_eq!(other.peer, Some(near));
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_ta4_autocrafter_crafts_to_its_recipe() {
    let mut client = join("tacrafter").await;
    let (end, _) = wind_power(&mut client, 0, &[(AUTOCRAFTER_TA4, 1), ("default:wood", 8)]).await;
    let crafter = V3s16 {
        x: end.x + 1,
        ..end
    };
    client
        .build(
            &[Step::new(crafter, AUTOCRAFTER_TA4).facing(Facing::PlusX)],
            &[],
        )
        .await
        .unwrap();
    // one plank makes four sticks
    let recipe = client
        .techage()
        .set_autocrafter_recipe(crafter, &[Some("default:wood")])
        .await
        .unwrap();
    assert_eq!(recipe.grid[0], Some(("default:wood".to_string(), 1)));
    wait_until(&mut client, "the sticks as the output", |c| {
        c.session()
            .world()
            .metadata(crafter)
            .and_then(|m| autocrafter(crafter, AUTOCRAFTER_TA4, m))
            .is_some_and(|r| r.output == Some(("default:stick".to_string(), 4)))
    })
    .await;
    let from = slot_of(&client, "default:wood");
    client
        .techage()
        .put_in(crafter, "src", from, 8)
        .await
        .unwrap();
    client.techage().start(crafter).await.unwrap();
    client
        .techage()
        .wait_for_machine(crafter, Duration::from_secs(60), |m| {
            m.list("dst")
                .is_some_and(|l| l.iter().flatten().any(|(n, _)| n == "default:stick"))
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_recipe_block_keeps_ten_recipes() {
    let mut client = join("tarecipes").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    give(&mut client, RECIPE_BLOCK, 1).await;
    give(&mut client, "default:wood", 1).await;
    let block = offset(corner, 4, 0, 4);
    client
        .build(&[Step::new(block, RECIPE_BLOCK)], &[])
        .await
        .unwrap();
    let first = client.techage().recipe_block(block).unwrap();
    assert_eq!((first.number, first.output), (Some(1), None));
    let wood = Some("default:wood");
    let set = client
        .techage()
        .set_recipe_block(block, &[wood, None, None, wood])
        .await
        .unwrap();
    assert_eq!(set.grid[3], Some(("default:wood".to_string(), 1)));
    // the next recipe is empty, and the first is there again after
    let second = client
        .techage()
        .turn_recipe_block(block, true)
        .await
        .unwrap();
    assert_eq!(second.number, Some(2));
    assert!(second.grid.iter().all(Option::is_none));
    let back = client
        .techage()
        .turn_recipe_block(block, false)
        .await
        .unwrap();
    assert_eq!(back.number, Some(1));
    assert_eq!(back.grid[0], Some(("default:wood".to_string(), 1)));
    // there is no recipe before the first
    let still = client
        .techage()
        .turn_recipe_block(block, false)
        .await
        .unwrap();
    assert_eq!(still.number, Some(1));
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_water_inlet_fills_a_tank() {
    let mut client = join("tawater").await;
    let floor = sea(&mut client).await;
    // the inlet is in the water, beside the platform's end
    let inlet = offset(floor, 13, -1, 0);
    let plan = water_line(inlet);
    for (item, count) in [
        (WATER_INLET, 1),
        (ta4_storage::PIPE, 2),
        (ta2_power::PUMP, 1),
        (liquids::TANK_TA4, 1),
    ] {
        give(&mut client, item, count).await;
    }
    client.techage().build_water_line(&plan).await.unwrap();
    assert!(client.techage().water_inlet(inlet).unwrap().working);
    client.techage().switch(plan.pump, true).await.unwrap();
    client.techage().watch(plan.tank).await.unwrap();
    wait_until(&mut client, "water in the tank", |c| {
        c.session()
            .world()
            .metadata(plan.tank)
            .and_then(|m| liquids::tank(plan.tank, liquids::TANK_TA4, m))
            .is_some_and(|t| t.amount() > 0)
    })
    .await;
    let tank = client.techage().tank(plan.tank).unwrap();
    assert_eq!(tank.liquid.unwrap().0, "techage:water");
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_furnace_heater_lets_an_industrial_furnace_cook() {
    let mut client = join("tafurnace").await;
    let (end, _) = wind_power(
        &mut client,
        0,
        &[
            (furnace::HEATER, 1),
            (furnace::FURNACE_TOP, 1),
            ("default:cobble", 2),
        ],
    )
    .await;
    let plan = furnace_on_grid(end);
    client.techage().build_furnace(&plan).await.unwrap();
    assert!(!client.techage().heater(plan.heater).unwrap().heating);
    let cobble = slot_of(&client, "default:cobble");
    client
        .techage()
        .put_in(plan.top, "src", cobble, 2)
        .await
        .unwrap();
    let menu = client
        .techage()
        .choose_furnace_output(plan.top, "default:obsidian")
        .await
        .unwrap();
    assert_eq!(menu.output.as_deref(), Some("default:obsidian"));
    // the heater heats once the furnace is started. Right after the grid changes the start may find no power; the button
    // then stops the furnace, and the next press tries again
    for _ in 0..8 {
        let started = client.techage().start(plan.top).await.unwrap();
        if started.state != Some(MachineState::Fault) {
            break;
        }
        client.techage().stop(plan.top).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    wait_until(&mut client, "the heater to heat", |c| {
        node_at(c, plan.heater).as_deref() == Some(furnace::HEATER_ON)
    })
    .await;
    assert!(client.techage().heater(plan.heater).unwrap().heating);
    // cobble becomes obsidian in an industrial furnace, which no ordinary
    // furnace does
    client
        .techage()
        .wait_for_machine(plan.top, Duration::from_secs(90), |m| {
            m.list("dst")
                .is_some_and(|l| l.iter().flatten().any(|(n, _)| n == "default:obsidian"))
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_move_controller_moves_blocks_up_and_back() {
    let mut client = join("tamove").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    give(&mut client, MOVE_CONTROLLER, 1).await;
    give(&mut client, "default:cobble", 2).await;
    let controller = offset(corner, 2, 0, 5);
    let blocks = [offset(corner, 6, 0, 5), offset(corner, 7, 0, 5)];
    client
        .build(
            &[
                Step::new(controller, MOVE_CONTROLLER),
                Step::new(blocks[0], "default:cobble"),
                Step::new(blocks[1], "default:cobble"),
            ],
            &[],
        )
        .await
        .unwrap();
    let recorded = client
        .techage()
        .record_blocks(controller, &blocks, Some("0,3,0"))
        .await
        .unwrap();
    assert_eq!(recorded.path.as_deref(), Some("0,3,0"));
    let up = blocks.map(|b| offset(b, 0, 3, 0));
    client
        .techage()
        .move_blocks(controller, false)
        .await
        .unwrap();
    wait_until(&mut client, "the blocks up", |c| {
        up.iter()
            .all(|p| node_at(c, *p).as_deref() == Some("default:cobble"))
            && blocks
                .iter()
                .all(|p| node_at(c, *p).as_deref() == Some("air"))
    })
    .await;
    client
        .techage()
        .move_blocks(controller, true)
        .await
        .unwrap();
    wait_until(&mut client, "the blocks back", |c| {
        blocks
            .iter()
            .all(|p| node_at(c, *p).as_deref() == Some("default:cobble"))
            && up.iter().all(|p| node_at(c, *p).as_deref() == Some("air"))
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the techage server from docker/mods-test"]
async fn live_a_turn_controller_turns_blocks_around_the_first() {
    let mut client = join("taturn").await;
    let corner = on_a_floor(&mut client, 2, 2).await;
    give(&mut client, TURN_CONTROLLER, 1).await;
    give(&mut client, "default:cobble", 2).await;
    let controller = offset(corner, 5, 0, 5);
    let blocks = [offset(controller, 2, 0, 0), offset(controller, 3, 0, 0)];
    client
        .build(
            &[
                Step::new(controller, TURN_CONTROLLER),
                Step::new(blocks[0], "default:cobble"),
                Step::new(blocks[1], "default:cobble"),
            ],
            &[],
        )
        .await
        .unwrap();
    client
        .techage()
        .record_blocks(controller, &blocks, None)
        .await
        .unwrap();
    client
        .techage()
        .turn_blocks(controller, true)
        .await
        .unwrap();
    // the blocks turn around the first one: the second, which was beside it
    // along +x, is beside it along +z now
    wait_until(&mut client, "the blocks turned", |c| {
        node_at(c, blocks[0]).as_deref() == Some("default:cobble")
            && node_at(c, offset(blocks[0], 0, 0, 1)).as_deref() == Some("default:cobble")
            && node_at(c, blocks[1]).as_deref() == Some("air")
    })
    .await;
}
