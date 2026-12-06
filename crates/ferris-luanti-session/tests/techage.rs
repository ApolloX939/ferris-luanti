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

use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::mods::ModError;
use ferris_luanti_session::mods::techage::{Machine, MachineState, machine};
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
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
