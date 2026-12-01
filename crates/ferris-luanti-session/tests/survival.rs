//! Integration tests against the survival test server: damage on, creative
//! mode off.
//!
//! These are opt-in (`#[ignore]`) and need the throwaway servers from
//! `docker/luanti-test` to be running:
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test survival -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_SURVIVAL_SERVER` to override the address (default
//! `127.0.0.1:30011`). Only ever point this at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::message::PointedThing;
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::path::PathOptions;
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_SURVIVAL_SERVER").unwrap_or_else(|_| "127.0.0.1:30011".to_string())
}

/// Joins under a name no earlier run used, and waits to be placed.
async fn join(tag: &str) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the survival server; is docker/luanti-test running?");
    client.wait_ready().await.expect("join");
    wait_until(&mut client, "a position and health", |c| {
        c.session().player().position().is_some() && c.session().player().hp().is_some()
    })
    .await;
    client
}

/// Reads events until `done` says the client has what the test waits for, and
/// returns the events read.
async fn wait_until(
    client: &mut TestClient,
    what: &str,
    mut done: impl FnMut(&TestClient) -> bool,
) -> Vec<Event> {
    let mut seen = Vec::new();
    timeout(Duration::from_secs(30), async {
        while !done(client) {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            seen.push(event);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}; saw {seen:?}"));
    seen
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_player_who_dies_is_told_and_can_respawn() {
    let mut client = join("die").await;
    assert_eq!(client.session().player().hp(), Some(20));

    client.send_command("ft_hurt", "3").await.unwrap();
    wait_until(&mut client, "the damage", |c| {
        c.session().player().hp() == Some(17)
    })
    .await;

    client.send_command("ft_hurt", "100").await.unwrap();
    let mut died = false;
    timeout(Duration::from_secs(30), async {
        while !died {
            let event = client.next_event().await.unwrap().unwrap();
            died = matches!(event, Event::Died);
        }
    })
    .await
    .expect("never told of the death");
    assert_eq!(client.session().player().hp(), Some(0));

    client.respawn().await.unwrap();
    wait_until(&mut client, "the respawn", |c| {
        c.session().player().hp() == Some(20)
    })
    .await;
    client.disconnect().await.unwrap();
}

/// Whether `list` of the player's inventory holds `count` of `name` at `index`.
fn holds(client: &TestClient, list: &str, index: usize, name: &str, count: u16) -> bool {
    client
        .session()
        .inventory()
        .item(list, index)
        .is_some_and(|i| i.name == name && i.count == count)
}

/// Gets `item` into the first slot of the hotbar, which must be empty.
async fn give(client: &mut TestClient, item: &str, name: &str, count: u16) {
    wait_until(client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    client.send_command("giveme", item).await.unwrap();
    wait_until(client, item, |c| holds(c, "main", 0, name, count)).await;
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_tree_is_crafted_into_planks() {
    let mut client = join("craft").await;
    give(&mut client, "default:tree", "default:tree", 1).await;

    client.move_items(1, "main", 0, "craft", 0).await.unwrap();
    wait_until(&mut client, "the preview", |c| {
        holds(c, "craftpreview", 0, "default:wood", 4)
    })
    .await;

    client.craft(1).await.unwrap();
    wait_until(&mut client, "the planks", |c| {
        holds(c, "craftresult", 0, "default:wood", 4)
    })
    .await;
    assert!(
        client
            .session()
            .inventory()
            .item("craft", 0)
            .is_none_or(|i| i.is_empty()),
        "the tree was used up"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_using_an_apple_eats_it_and_heals() {
    let mut client = join("eat").await;
    client.send_command("ft_hurt", "5").await.unwrap();
    wait_until(&mut client, "the damage", |c| {
        c.session().player().hp() == Some(15)
    })
    .await;
    give(&mut client, "default:apple 2", "default:apple", 2).await;

    client.use_item(PointedThing::Nothing).await.unwrap();
    wait_until(&mut client, "the meal", |c| {
        c.session().player().hp() == Some(17) && holds(c, "main", 0, "default:apple", 1)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_punch_reaches_an_entity() {
    let mut client = join("punch").await;
    give(&mut client, "default:stick", "default:stick", 1).await;
    let target = |c: &TestClient| {
        c.session()
            .world()
            .objects()
            .find(|o| o.name == "ferris_test:target")
            .map(|o| o.id)
    };
    client.send_command("ft_target", "").await.unwrap();
    wait_until(&mut client, "the target", |c| target(c).is_some()).await;

    client.punch(target(&client).unwrap()).await.unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            if let Event::Chat { message, .. } = client.next_event().await.unwrap().unwrap()
                && message.contains("ferris_test: punched with default:stick")
            {
                return;
            }
        }
    })
    .await
    .expect("the target never felt it");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_right_click_reaches_an_entity() {
    let mut client = join("click").await;
    give(&mut client, "default:stick", "default:stick", 1).await;
    let target = |c: &TestClient| {
        c.session()
            .world()
            .objects()
            .find(|o| o.name == "ferris_test:target")
            .map(|o| o.id)
    };
    client.send_command("ft_target", "").await.unwrap();
    wait_until(&mut client, "the target", |c| target(c).is_some()).await;

    client
        .interact_object(target(&client).unwrap())
        .await
        .unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            if let Event::Chat { message, .. } = client.next_event().await.unwrap().unwrap()
                && message.contains("ferris_test: right-clicked with default:stick")
            {
                return;
            }
        }
    })
    .await
    .expect("the target never felt it");
    client.disconnect().await.unwrap();
}

/// The name of the node at `pos`, if that part of the map is known.
fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_stone_is_dug_with_a_pick_in_the_time_the_server_expects() {
    let mut client = join("dig").await;
    // the ground is bare stone, which a hand cannot dig outside creative mode
    let mut found = None;
    wait_until(&mut client, "stone beside the player", |c| {
        let p = c.session().player().position().unwrap();
        let (x, y, z) = (p.x.round() as i16, p.y.floor() as i16, p.z.round() as i16);
        found = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1)]
            .into_iter()
            .flat_map(|(dx, dz)| {
                (0..4).map(move |down| V3s16 {
                    x: x + dx,
                    y: y - down,
                    z: z + dz,
                })
            })
            .find(|&pos| node_at(c, pos).as_deref() == Some("default:stone"));
        found.is_some()
    })
    .await;
    let pos = found.unwrap();
    assert!(!client.session().dig_params(pos).unwrap().diggable);

    give(&mut client, "default:pick_wood", "default:pick_wood", 1).await;
    let params = client.session().dig_params(pos).unwrap();
    assert!(params.diggable && params.time > 0.5, "{params:?}");

    client.dig(pos).await.unwrap();
    wait_until(&mut client, "the stone to give way", |c| {
        node_at(c, pos).as_deref() == Some("air")
            && holds(c, "main", 1, "default:cobble", 1)
            && c.session().wielded_item().is_some_and(|i| i.wear > 0)
    })
    .await;
    // a dig the server refused would be put back
    let _ = timeout(Duration::from_secs(2), async {
        while client.next_event().await.unwrap().is_some() {}
    })
    .await;
    assert_eq!(node_at(&client, pos).as_deref(), Some("air"));
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_hazard_is_reported_walked_around_and_really_hurts() {
    // the arena's corner, and its node that hurts (see the test mod)
    let at = |x: i16, y: i16, z: i16| V3s16 {
        x: -200 + x,
        y: 8 + y,
        z: -200 + z,
    };
    let hurt = at(16, 1, 5);
    let mut client = join("hazard").await;
    client
        .run_command("ft_arena", "", ReplyTiming::default())
        .await
        .unwrap();
    let start = at(14, 1, 5);
    client
        .send_command("teleport", &format!("{},{},{}", start.x, start.y, start.z))
        .await
        .unwrap();
    wait_until(&mut client, "the arena", |c| {
        node_at(c, hurt).as_deref() == Some("ferris_test:hurt")
            && node_at(c, at(2, 0, 2)).as_deref() == Some("default:water_source")
            && c.session()
                .player()
                .position()
                .is_some_and(|p| (p.x - f32::from(start.x)).abs() < 1.0)
    })
    .await;

    let hazard = client.session().hazard_at(hurt).unwrap();
    assert_eq!(hazard.damage_per_second, 4);
    assert!(!client.session().hazard_at(start).unwrap().is_dangerous());
    // the arena's pool drowns
    assert_eq!(client.session().hazard_at(at(2, 0, 2)).unwrap().drowning, 1);

    let goal = at(18, 1, 5);
    let find = |c: &mut TestClient, options: &PathOptions| c.find_path(goal, options).unwrap();
    let safe = find(&mut client, &PathOptions::default());
    assert!(!safe.contains(&hurt), "{safe:?}");
    let straight = find(
        &mut client,
        &PathOptions::default().with_avoid_hazards(false),
    );
    assert!(straight.contains(&hurt), "{straight:?}");

    client
        .send_command("teleport", &format!("{},{},{}", hurt.x, hurt.y, hurt.z))
        .await
        .unwrap();
    wait_until(&mut client, "the damage", |c| {
        c.session().player().hp().is_some_and(|hp| hp < 20)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_long_fall_hurts_and_a_short_one_does_not() {
    use ferris_luanti_session::physics::WalkInput;

    /// Teleports `height` nodes up and walks until standing again.
    async fn drop_from(client: &mut TestClient, height: i16) {
        let p = client.session().player().position().unwrap();
        let (x, y, z) = (p.x.round() as i16, p.y.round() as i16, p.z.round() as i16);
        let to = y + height;
        client
            .send_command("teleport", &format!("{x},{to},{z}"))
            .await
            .unwrap();
        wait_until(client, "the teleport", |c| {
            c.session()
                .player()
                .position()
                .is_some_and(|p| (p.y - f32::from(to)).abs() < 1.5)
        })
        .await;
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        timeout(Duration::from_secs(20), async {
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        client.walk(WalkInput::default(), 0.05).unwrap();
                        if client.session().player().on_ground() {
                            return;
                        }
                    }
                    event = client.next_event() => {
                        event.unwrap().unwrap();
                    }
                }
            }
        })
        .await
        .expect("never landed");
    }

    /// Reads events for a while, so the server's answer arrives.
    async fn listen(client: &mut TestClient) {
        let _ = timeout(Duration::from_secs(2), async {
            while client.next_event().await.unwrap().is_some() {}
        })
        .await;
    }

    let mut client = join("fall").await;
    listen(&mut client).await;
    // players spawn above the ground: land first, to measure from it
    drop_from(&mut client, 0).await;
    listen(&mut client).await;
    drop_from(&mut client, 3).await;
    listen(&mut client).await;
    assert_eq!(client.session().player().hp(), Some(20));

    drop_from(&mut client, 12).await;
    listen(&mut client).await;
    let hp = client.session().player().hp().unwrap();
    // 12 nodes land near 22 nodes a second: about 8 points
    assert!((8..=16).contains(&hp), "hp {hp}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_mob_that_bites_is_learned_to_be_hostile() {
    use ferris_luanti_session::hostility::Subject;

    let mut client = join("bitten").await;
    // away from where the other tests leave their entities
    let x = 100 + i16::try_from(std::process::id() % 100).unwrap();
    client
        .send_command("teleport", &format!("{x},9,100"))
        .await
        .unwrap();
    wait_until(&mut client, "the teleport", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| (p.x - f32::from(x)).abs() < 1.0)
    })
    .await;
    let biter = Subject::Entity("ferris_test:biter".into());
    assert!(!client.session().hostility().is_hostile(&biter));

    client.send_command("ft_biter", "").await.unwrap();
    wait_until(&mut client, "being sure of the biter", |c| {
        c.session().hostility().is_hostile(&biter)
    })
    .await;
    let record = *client.session().hostility().record(&biter).unwrap();
    assert!(record.hits >= 2, "{record:?}");
    let seen = client
        .session()
        .world()
        .objects()
        .find(|o| o.name == "ferris_test:biter")
        .map(|o| o.id)
        .unwrap();
    assert!(client.session().is_hostile_object(seen));
    client.disconnect().await.unwrap();
}
