//! Tests against Mineclonia: need the server from `docker/mineclonia-test`,
//! which takes two minutes or so to load. A new player stands on open ground
//! at the spawn of a generated world, in survival.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test mineclonia -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::inventory::{InventoryAction, InventoryLocation};
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::path::{PathOptions, feet_node};
use ferris_luanti_session::session::{Config, Event, MediaPolicy, Session};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

/// A new player, once it stands somewhere in a world that has arrived.
async fn join(tag: &str) -> TestClient {
    let server = std::env::var("FERRIS_LUANTI_MINECLONIA_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30012".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/mineclonia-test running?");
    client.wait_ready().await.unwrap();
    wait_until(&mut client, "the ground and the inventory", |s| {
        s.inventory_formspec().is_some() && s.hotbar_size() > 0 && !open_ground(s).is_empty()
    })
    .await;
    // let the rest of the blocks around come
    let _ = timeout(Duration::from_secs(3), async {
        loop {
            client.next_event().await.unwrap().expect("closed");
        }
    })
    .await;
    client
}

/// Reads events until the session is as `done` wants.
async fn wait_until(
    client: &mut TestClient,
    what: &str,
    done: impl Fn(&Session<SrpLogin>) -> bool,
) {
    timeout(Duration::from_secs(30), async {
        while !done(client.session()) {
            client.next_event().await.unwrap().expect("closed");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("waited for {what}"));
}

/// The next form the server shows whose name starts with `prefix`, and its
/// name.
async fn shown(client: &mut TestClient, prefix: &str) -> (String, String) {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Event::ShowFormspec { formname, formspec }) =
                client.next_event().await.unwrap()
                && formname.starts_with(prefix)
            {
                return (formname, formspec);
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {prefix} form was shown"))
}

fn name_at(session: &Session<SrpLogin>, at: V3s16) -> Option<&str> {
    session.node_name(session.world().node(at)?.content)
}

fn up(at: V3s16, by: i16) -> V3s16 {
    V3s16 { y: at.y + by, ..at }
}

/// Places two or three nodes from the player with air in them and above
/// them, on top of a node that holds another: where to build, nearest first.
fn open_ground(session: &Session<SrpLogin>) -> Vec<V3s16> {
    let Some(feet) = session.player().position().and_then(feet_node) else {
        return Vec::new();
    };
    let solid = |at| {
        matches!(
            name_at(session, at),
            Some(
                "mcl_core:dirt"
                    | "mcl_core:mycelium"
                    | "mcl_core:dirt_with_grass"
                    | "mcl_core:stone"
                    | "mcl_core:sand"
            )
        )
    };
    let air = |at| name_at(session, at) == Some("air");
    let mut spots = Vec::new();
    for dx in -3..=3_i16 {
        for dz in -3..=3_i16 {
            for dy in [0, -1, 1] {
                let at = V3s16 {
                    x: feet.x + dx,
                    y: feet.y + dy,
                    z: feet.z + dz,
                };
                if dx.abs().max(dz.abs()) >= 2 && air(at) && air(up(at, 1)) && solid(up(at, -1)) {
                    spots.push(at);
                }
            }
        }
    }
    spots.sort_by_key(|p| (p.x - feet.x).pow(2) + (p.z - feet.z).pow(2));
    spots
}

fn count(session: &Session<SrpLogin>, item: &str) -> u32 {
    session.inventory().list("main").map_or(0, |list| {
        list.items
            .iter()
            .filter(|s| s.name == item)
            .map(|s| u32::from(s.count))
            .sum()
    })
}

/// Gives the player `count` of `item` and wields it.
async fn take_up(client: &mut TestClient, item: &str, number: u32) {
    client
        .send_command("giveme", &format!("{item} {number}"))
        .await
        .unwrap();
    wait_until(client, item, |s| count(s, item) == number).await;
    client.wield_item(item).await.unwrap();
}

/// Places the wielded item on the ground at `at`.
async fn put(client: &mut TestClient, at: V3s16) {
    client.look_at(up(at, -1));
    client.place(up(at, -1), at).await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Mineclonia server from docker/mineclonia-test"]
async fn live_a_client_joins_and_is_given_the_world_and_inventory() {
    let client = join("mcl").await;
    let session = client.session();
    assert_eq!(session.player().hp(), Some(20));
    assert_eq!(session.inventory().list("main").unwrap().items.len(), 36);
    let form = session.inventory_formspec().unwrap();
    assert!(
        Formspec::parse(form)
            .elements
            .iter()
            .any(|e| matches!(e, Element::List { .. })),
        "{form}"
    );
}

#[tokio::test]
#[ignore = "needs the Mineclonia server from docker/mineclonia-test"]
async fn live_the_player_walks_without_the_server_objecting() {
    let mut client = join("walk").await;
    let start = client
        .session()
        .player()
        .position()
        .and_then(feet_node)
        .unwrap();
    // the furthest of the nodes around that a way leads to
    let (to, path) = (4..=10_i16)
        .rev()
        .flat_map(|r| [(r, 0), (0, r), (-r, 0), (0, -r)])
        .flat_map(|(dx, dz)| {
            (-3..=3).map(move |dy| V3s16 {
                x: start.x + dx,
                y: start.y + dy,
                z: start.z + dz,
            })
        })
        .find_map(|to| {
            let path = client.find_path(to, &PathOptions::default()).ok()?;
            Some((to, path))
        })
        .expect("no way anywhere from spawn");
    client
        .walk_path(path, Duration::from_secs(30))
        .await
        .unwrap();
    let moved = timeout(Duration::from_secs(2), async {
        loop {
            if let Some(Event::Moved { position, .. }) = client.next_event().await.unwrap() {
                return position;
            }
        }
    })
    .await;
    assert!(moved.is_err(), "the server moved the player to {moved:?}");
    let position = client.session().player().position().unwrap();
    assert_eq!(feet_node(position), Some(to), "{position:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Mineclonia server from docker/mineclonia-test"]
async fn live_a_node_is_placed_dug_and_picked_up() {
    let mut client = join("dig").await;
    let cobble = "mcl_core:cobble";
    take_up(&mut client, cobble, 1).await;
    let at = open_ground(client.session())[0];
    put(&mut client, at).await;
    wait_until(&mut client, "the cobble placed", |s| {
        name_at(s, at) == Some(cobble) && count(s, cobble) == 0
    })
    .await;

    // cobble drops nothing to a bare hand
    take_up(&mut client, "mcl_tools:pick_wood", 1).await;
    client.look_at(at);
    client.dig(at).await.unwrap();
    wait_until(&mut client, "the cobble dug", |s| {
        name_at(s, at) == Some("air")
    })
    .await;
    // the drop lies there until the player comes near enough to draw it in
    client
        .go_to(at, &PathOptions::default(), Duration::from_secs(20))
        .await
        .unwrap();
    wait_until(&mut client, "the cobble collected", |s| {
        count(s, cobble) == 1
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Mineclonia server from docker/mineclonia-test"]
async fn live_a_signs_form_is_answered() {
    let mut client = join("sign").await;
    take_up(&mut client, "mcl_signs:wall_sign_oak", 1).await;
    let at = open_ground(client.session())[0];
    put(&mut client, at).await;
    let (name, form) = shown(&mut client, "mcl_signs:set_text_").await;

    let mut form = client.session().open_form(&form);
    assert!(form.set_text("text", "Ferris was here"));
    let done = form.press("submit").unwrap();
    client.send_form_fields(&name, &done).await.unwrap();

    // opening it again shows what the server kept
    client.right_click(at).await.unwrap();
    let (_, form) = shown(&mut client, &name).await;
    assert!(form.contains("Ferris was here"), "{form}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Mineclonia server from docker/mineclonia-test"]
async fn live_a_chest_is_opened_filled_and_emptied() {
    let mut client = join("chest").await;
    let dirt = "mcl_core:dirt";
    take_up(&mut client, "mcl_chests:chest", 1).await;
    let at = open_ground(client.session())[0];
    put(&mut client, at).await;
    wait_until(&mut client, "the chest placed", |s| {
        name_at(s, at).is_some_and(|n| n.starts_with("mcl_chests:"))
    })
    .await;

    take_up(&mut client, dirt, 5).await;
    client.right_click(at).await.unwrap();
    let (name, form) = shown(&mut client, "mcl_chests:").await;
    let node = InventoryLocation::NodeMeta(at);
    assert!(
        Formspec::parse(&form)
            .elements
            .iter()
            .any(|e| matches!(e, Element::List { .. })),
        "{form}"
    );

    let held = |s: &Session<SrpLogin>| {
        let list = &s.inventory().list("main").unwrap().items;
        u32::try_from(list.iter().position(|i| i.name == dirt).unwrap()).unwrap()
    };
    let in_chest = |s: &Session<SrpLogin>| {
        s.world()
            .metadata(at)
            .and_then(|m| m.inventory.item("main", 0))
            .filter(|i| i.name == dirt)
            .map_or(0, |i| i.count)
    };
    let from = held(client.session());
    client
        .inventory_action(InventoryAction::Move {
            count: 0,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".into(),
            from_index: from,
            to: node.clone(),
            to_list: "main".into(),
            to_index: 0,
        })
        .await
        .unwrap();
    wait_until(&mut client, "the dirt in the chest", |s| {
        in_chest(s) == 5 && count(s, dirt) == 0
    })
    .await;

    client
        .inventory_action(InventoryAction::Move {
            count: 0,
            from: node,
            from_list: "main".into(),
            from_index: 0,
            to: InventoryLocation::CurrentPlayer,
            to_list: "main".into(),
            to_index: from,
        })
        .await
        .unwrap();
    wait_until(&mut client, "the dirt back", |s| count(s, dirt) == 5).await;

    // closing it is an answer too
    let close = client.session().open_form(&form).close();
    client.send_form_fields(&name, &close).await.unwrap();
    client.disconnect().await.unwrap();
}
