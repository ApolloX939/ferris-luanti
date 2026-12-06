//! Integration tests against the `logistica` test server from
//! `docker/mods-test`: Minetest Game with Logistica, in survival.
//!
//! These are opt-in (`#[ignore]`):
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test logistica -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_LOGISTICA_SERVER` to override the address (default
//! `127.0.0.1:30018`). Only ever point this at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::inventory::{InventoryAction, InventoryLocation};
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::mods::ModError;
use ferris_luanti_session::mods::logistica::{
    AUTOCRAFTING_UPGRADE, AccessPoint, CraftingTab, Filter, MassStorage, PageTurn,
    RECURSIVE_UPGRADE, ShownRecipe, SlotSettings, Sort, Step, Synchronization, WIRELESS_ACCESS_PAD,
    WIRELESS_CRYSTAL, mass_storage, pad, synchronization,
};
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_LOGISTICA_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30018".to_string())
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
        .expect("could not reach the logistica server; is docker/mods-test running?");
    client.wait_ready().await.expect("join");
    wait_until(&mut client, "a position and an inventory", |c| {
        c.session().player().position().is_some() && c.session().inventory().list("main").is_some()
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

fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

/// The places in a network the test mod builds (`/ft_logistica`), from its
/// corner.
struct Network {
    corner: V3s16,
}

impl Network {
    fn at(&self, dx: i16, dz: i16) -> V3s16 {
        V3s16 {
            x: self.corner.x + dx,
            y: self.corner.y,
            z: self.corner.z + dz,
        }
    }

    fn access_point(&self) -> V3s16 {
        self.at(1, 1)
    }
}

/// Has the test mod build a new network (with `many`, holding 60 more kinds
/// of item in a second supplier chest), goes to stand by it, and waits for
/// it to be in sight.
async fn new_network(client: &mut TestClient, options: &str) -> Network {
    client.send_command("ft_logistica", options).await.unwrap();
    let line = timeout(Duration::from_secs(30), async {
        loop {
            let event = client.next_event().await.unwrap().unwrap();
            if let Event::Chat { message, .. } = event
                && let Some(rest) = message.strip_prefix("ferris_test: logistica network at ")
            {
                return rest.to_string();
            }
        }
    })
    .await
    .expect("no network built");
    let n: Vec<i16> = line.split(' ').map(|w| w.parse().unwrap()).collect();
    let network = Network {
        corner: V3s16 {
            x: n[0],
            y: n[1],
            z: n[2],
        },
    };
    let stand = network.at(3, 4);
    client
        .send_command("teleport", &format!("{},{},{}", stand.x, stand.y, stand.z))
        .await
        .unwrap();
    let ap = network.access_point();
    wait_until(client, "the network", |c| {
        node_at(c, ap).as_deref() == Some("logistica:access_point")
    })
    .await;
    network
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_lists_what_the_network_holds() {
    let mut client = join("ap").await;
    let network = new_network(&mut client, "").await;

    let ap = client
        .logistica()
        .open_access_point(network.access_point())
        .await
        .unwrap();
    let count = |name: &str| {
        ap.items
            .iter()
            .find(|i| i.name == name)
            .map(|i| (i.count, i.rounded))
    };
    // the mass storage, the supplier chest and the tool chest
    assert_eq!(count("default:cobble"), Some((50, false)), "{ap:?}");
    assert_eq!(count("default:dirt"), Some((30, false)));
    assert_eq!(count("default:wood"), Some((20, false)));
    assert_eq!(count("default:apple"), Some((10, false)));
    assert_eq!(count("default:pick_steel"), Some((1, false)));
    assert_eq!((ap.page, ap.pages), (1, 1));
    client.disconnect().await.unwrap();
}

/// How many of `name` the player's main list holds.
fn count_of(client: &TestClient, name: &str) -> u32 {
    client.session().inventory().list("main").map_or(0, |l| {
        l.items
            .iter()
            .filter(|i| i.name == name)
            .map(|i| u32::from(i.count))
            .sum()
    })
}

fn listed(ap: &AccessPoint, name: &str) -> Option<u32> {
    ap.items.iter().find(|i| i.name == name).map(|i| i.count)
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_items_are_taken_from_and_put_back_into_a_network() {
    let mut client = join("take").await;
    let network = new_network(&mut client, "").await;
    let ap = client
        .logistica()
        .open_access_point(network.access_point())
        .await
        .unwrap();

    // take ten cobble out
    let ap = client
        .logistica()
        .take(&ap, "default:cobble", 10)
        .await
        .unwrap();
    wait_until(&mut client, "the cobble", |c| {
        count_of(c, "default:cobble") == 10
    })
    .await;
    assert_eq!(listed(&ap, "default:cobble"), Some(40), "{ap:?}");
    assert_eq!(ap.error, None);

    // put four back, from the slot they are in
    let slot = client
        .session()
        .inventory()
        .list("main")
        .unwrap()
        .items
        .iter()
        .position(|i| i.name == "default:cobble")
        .unwrap();
    let ap = client
        .logistica()
        .deposit(&ap, u32::try_from(slot).unwrap(), 4)
        .await
        .unwrap();
    wait_until(&mut client, "the cobble to go", |c| {
        count_of(c, "default:cobble") == 6
    })
    .await;
    assert_eq!(listed(&ap, "default:cobble"), Some(44), "{ap:?}");

    // and the rest, with dirt the network has room for
    client
        .send_command("giveme", "default:dirt 3")
        .await
        .unwrap();
    wait_until(&mut client, "the dirt", |c| {
        count_of(c, "default:dirt") == 3
    })
    .await;
    let ap = client.logistica().deposit_all(&ap).await.unwrap();
    wait_until(&mut client, "the deposit", |c| {
        count_of(c, "default:cobble") == 0 && count_of(c, "default:dirt") == 0
    })
    .await;
    assert_eq!(listed(&ap, "default:cobble"), Some(50), "{ap:?}");
    assert_eq!(listed(&ap, "default:dirt"), Some(33));
    client.disconnect().await.unwrap();
}

fn names(ap: &AccessPoint) -> Vec<&str> {
    ap.items.iter().map(|i| i.name.as_str()).collect()
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_searches_filters_and_sorts() {
    let mut client = join("find").await;
    let network = new_network(&mut client, "").await;
    let mut logistica = client.logistica();
    let ap = logistica
        .open_access_point(network.access_point())
        .await
        .unwrap();
    assert_eq!(
        (ap.filter, ap.sort, ap.search.as_str()),
        (Filter::All, Sort::Name, "")
    );

    // most first
    let ap = logistica.sort(&ap, Sort::Count).await.unwrap();
    assert_eq!(ap.sort, Sort::Count);
    assert_eq!(
        names(&ap),
        [
            "default:cobble",
            "default:dirt",
            "default:wood",
            "default:apple",
            "default:pick_steel"
        ]
    );

    // the pick is the only tool; an apple is a node in Minetest Game
    let ap = logistica.filter(&ap, Filter::Tools).await.unwrap();
    assert_eq!(ap.filter, Filter::Tools);
    assert_eq!(names(&ap), ["default:pick_steel"]);
    let ap = logistica.filter(&ap, Filter::Nodes).await.unwrap();
    assert_eq!(
        names(&ap),
        [
            "default:cobble",
            "default:dirt",
            "default:wood",
            "default:apple"
        ]
    );

    // a search looks in the descriptions, or a group
    let ap = logistica.search(&ap, "cobble").await.unwrap();
    assert_eq!(ap.search, "cobble");
    assert_eq!(names(&ap), ["default:cobble"]);
    let ap = logistica.search(&ap, "group:wood").await.unwrap();
    assert_eq!(names(&ap), ["default:wood"]);
    let ap = logistica.clear_search(&ap).await.unwrap();
    assert_eq!(ap.search, "");
    assert_eq!(ap.items.len(), 4);
    let ap = logistica.filter(&ap, Filter::All).await.unwrap();
    assert_eq!(ap.items.len(), 5);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_turns_its_pages() {
    let mut client = join("pages").await;
    let network = new_network(&mut client, "many").await;
    let mut logistica = client.logistica();
    let ap = logistica
        .open_access_point(network.access_point())
        .await
        .unwrap();
    // 5 kinds and 60 more, 48 to a page
    assert_eq!((ap.page, ap.pages, ap.items.len()), (1, 2, 48), "{ap:?}");

    let first = names(&ap)
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let ap = logistica.turn_page(&ap, PageTurn::Next).await.unwrap();
    assert_eq!((ap.page, ap.items.len()), (2, 17));
    assert!(ap.items.iter().all(|i| !first.contains(&i.name)));
    // there is no page after the last: nothing changes
    let ap = logistica.turn_page(&ap, PageTurn::Last).await.unwrap();
    assert_eq!(ap.page, 2);
    let ap = logistica.turn_page(&ap, PageTurn::Previous).await.unwrap();
    assert_eq!(ap.page, 1);
    assert_eq!(names(&ap), first);
    let ap = logistica.turn_page(&ap, PageTurn::Last).await.unwrap();
    assert_eq!(ap.page, 2);
    let ap = logistica.turn_page(&ap, PageTurn::First).await.unwrap();
    assert_eq!(ap.page, 1);
    client.disconnect().await.unwrap();
}

impl Network {
    fn requester(&self) -> V3s16 {
        self.at(3, 1)
    }

    /// The chest, or furnace, the requester fills.
    fn target(&self) -> V3s16 {
        self.at(3, 2)
    }
}

/// How many of `name` the node at `pos` holds in its list `list`, as far as
/// the client knows.
fn held(client: &TestClient, pos: V3s16, list: &str, name: &str) -> u32 {
    client
        .session()
        .world()
        .metadata(pos)
        .and_then(|m| m.inventory.list(list))
        .map_or(0, |l| {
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

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_requester_keeps_a_chest_stocked() {
    let mut client = join("req").await;
    let network = new_network(&mut client, "").await;
    let pos = network.requester();

    let requester = client.logistica().requester(pos).unwrap();
    assert!(!requester.on, "{requester:?}");
    assert_eq!(requester.target_list, "main");
    assert_eq!(requester.slots.len(), 8);
    assert!(
        requester
            .slots
            .iter()
            .all(|s| s.item.is_none() && s.amount == 0)
    );

    // ask for 5 dirt, with dirt of the player's own to show which item
    client.send_command("giveme", "default:dirt").await.unwrap();
    wait_until(&mut client, "the dirt", |c| {
        count_of(c, "default:dirt") == 1
    })
    .await;
    let from = slot_of(&client, "default:dirt");
    let requester = client
        .logistica()
        .set_request(pos, 2, Some(from), 5)
        .await
        .unwrap();
    let slot = &requester.slots[2];
    assert_eq!(
        (slot.item.as_deref(), slot.amount),
        (Some("default:dirt"), 5)
    );
    // the player keeps their dirt
    assert_eq!(count_of(&client, "default:dirt"), 1);

    // switched on, it fills the chest
    let requester = client
        .logistica()
        .set_requester_on(pos, true)
        .await
        .unwrap();
    assert!(requester.on);
    let chest = network.target();
    wait_until(&mut client, "the chest to fill", |c| {
        held(c, chest, "main", "default:dirt") == 5
    })
    .await;

    // a new amount, for the item already there
    let requester = client
        .logistica()
        .set_request(pos, 2, None, 8)
        .await
        .unwrap();
    assert_eq!(requester.slots[2].amount, 8);
    wait_until(&mut client, "the chest to fill more", |c| {
        held(c, chest, "main", "default:dirt") == 8
    })
    .await;

    let requester = client.logistica().clear_request(pos, 2).await.unwrap();
    assert_eq!(requester.slots[2].item, None);
    let requester = client
        .logistica()
        .set_requester_on(pos, false)
        .await
        .unwrap();
    assert!(!requester.on);
    client.disconnect().await.unwrap();
}

impl Network {
    fn mass_storage(&self) -> V3s16 {
        self.at(2, 1)
    }
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_mass_storage_is_read_from_the_map() {
    let mut client = join("mass").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();
    wait_until(&mut client, "the mass storage's metadata", |c| {
        c.session()
            .world()
            .metadata(pos)
            .and_then(|m| mass_storage(pos, m))
            .is_some()
    })
    .await;
    let storage = client.logistica().mass_storage(pos).unwrap();
    assert_eq!(storage.capacity, 1024, "{storage:?}");
    assert_eq!(storage.slots.len(), 8);
    let held: Vec<_> = storage
        .slots
        .iter()
        .map(|s| (s.item.as_deref(), s.count))
        .collect();
    assert_eq!(
        held[..4],
        [
            (Some("default:cobble"), 50),
            (Some("default:dirt"), 30),
            (Some("default:wood"), 20),
            (None, 0)
        ]
    );
    assert!(
        storage
            .slots
            .iter()
            .all(|s| s.reserve == 0 && s.demand == 0 && !s.demand_crafting)
    );
    assert_eq!(storage.front_image, None);
    assert_eq!(storage.upgrades, [None, None, None, None]);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_mass_storage_slot_keeps_its_reserve_from_a_requester() {
    let mut client = join("reserve").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();

    // leave 45 of the 50 cobble
    let settings = SlotSettings {
        reserve: 45,
        demand: 7,
        demand_crafting: true,
    };
    let storage = client
        .logistica()
        .set_storage_slot(pos, 0, settings)
        .await
        .unwrap();
    let slot = &storage.slots[0];
    assert_eq!(
        (slot.reserve, slot.demand, slot.demand_crafting),
        (45, 7, true),
        "{storage:?}"
    );

    // a requester asking for 10 gets only the 5 over the reserve
    client
        .send_command("giveme", "default:cobble")
        .await
        .unwrap();
    wait_until(&mut client, "the cobble", |c| {
        count_of(c, "default:cobble") == 1
    })
    .await;
    let requester = network.requester();
    let from = slot_of(&client, "default:cobble");
    client
        .logistica()
        .set_request(requester, 0, Some(from), 10)
        .await
        .unwrap();
    client
        .logistica()
        .set_requester_on(requester, true)
        .await
        .unwrap();
    let chest = network.target();
    wait_until(&mut client, "the chest to fill", |c| {
        held(c, chest, "main", "default:cobble") == 5
    })
    .await;
    // and no more, after a few of the requester's turns
    tokio::time::sleep(Duration::from_secs(3)).await;
    let storage = client.logistica().mass_storage(pos).unwrap();
    assert_eq!(storage.slots[0].count, 45);
    assert_eq!(held(&client, chest, "main", "default:cobble"), 5);

    // a reserve or demand past the capacity is the capacity
    let settings = SlotSettings {
        reserve: 5000,
        demand: 0,
        demand_crafting: false,
    };
    let storage = client
        .logistica()
        .set_storage_slot(pos, 0, settings)
        .await
        .unwrap();
    let slot = &storage.slots[0];
    assert_eq!(
        (slot.reserve, slot.demand, slot.demand_crafting),
        (1024, 0, false)
    );
    client.disconnect().await.unwrap();
}

/// Gives the player one `item` and returns the slot it is in.
async fn give_one(client: &mut TestClient, item: &str) -> u32 {
    client.send_command("giveme", item).await.unwrap();
    wait_until(client, item, |c| count_of(c, item) == 1).await;
    slot_of(client, item)
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_mass_storage_slot_is_set_to_an_item_and_pulls_its_demand() {
    let mut client = join("slot").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();

    // the fourth slot takes apples, from the player's own, which they keep
    let from = give_one(&mut client, "default:apple").await;
    let storage = client
        .logistica()
        .set_storage_item(pos, 3, from)
        .await
        .unwrap();
    assert_eq!(
        storage.slots[3].item.as_deref(),
        Some("default:apple"),
        "{storage:?}"
    );
    assert_eq!(count_of(&client, "default:apple"), 1);

    // and pulls 6 of the supplier chest's 10
    let settings = SlotSettings {
        reserve: 0,
        demand: 6,
        demand_crafting: false,
    };
    client
        .logistica()
        .set_storage_slot(pos, 3, settings)
        .await
        .unwrap();
    wait_until(&mut client, "the apples", |c| {
        mass_storage(pos, c.session().world().metadata(pos).unwrap())
            .unwrap()
            .slots[3]
            .count
            == 6
    })
    .await;

    // a slot holding items keeps its item
    let error = client
        .logistica()
        .clear_storage_item(pos, 3)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotEmpty)),
        "{error:?}"
    );
    let from = give_one(&mut client, "default:stone").await;
    let error = client
        .logistica()
        .set_storage_item(pos, 0, from)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotEmpty)),
        "{error:?}"
    );

    // an empty one is set and cleared
    let storage = client
        .logistica()
        .set_storage_item(pos, 4, from)
        .await
        .unwrap();
    assert_eq!(storage.slots[4].item.as_deref(), Some("default:stone"));
    let storage = client.logistica().clear_storage_item(pos, 4).await.unwrap();
    assert_eq!(storage.slots[4].item, None);
    assert_eq!(count_of(&client, "default:stone"), 1);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_items_are_stored_in_and_taken_from_a_mass_storage() {
    let mut client = join("store").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();
    let stored =
        |s: &MassStorage| s.slots.iter().map(|s| s.count).collect::<Vec<_>>()[..3].to_vec();

    // 15 of 20 cobble, through the input slot
    client
        .send_command("giveme", "default:cobble 20")
        .await
        .unwrap();
    wait_until(&mut client, "the cobble", |c| {
        count_of(c, "default:cobble") == 20
    })
    .await;
    let from = slot_of(&client, "default:cobble");
    let storage = client.logistica().store(pos, from, 15).await.unwrap();
    assert_eq!(stored(&storage), [65, 30, 20], "{storage:?}");
    wait_until(&mut client, "the cobble to go", |c| {
        count_of(c, "default:cobble") == 5
    })
    .await;

    // everything it has a slot for, with Deposit
    for item in ["default:dirt 10", "default:apple 3"] {
        client.send_command("giveme", item).await.unwrap();
    }
    wait_until(&mut client, "the dirt and apples", |c| {
        count_of(c, "default:dirt") == 10 && count_of(c, "default:apple") == 3
    })
    .await;
    let storage = client.logistica().store_all(pos).await.unwrap();
    assert_eq!(stored(&storage), [70, 40, 20], "{storage:?}");
    wait_until(&mut client, "the deposit", |c| {
        count_of(c, "default:cobble") == 0 && count_of(c, "default:dirt") == 0
    })
    .await;
    assert_eq!(count_of(&client, "default:apple"), 3);

    // nowhere for apples to go
    let from = slot_of(&client, "default:apple");
    let error = client.logistica().store(pos, from, 1).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoRoom)),
        "{error:?}"
    );

    // 30 cobble back out
    let storage = client
        .logistica()
        .take_from_storage(pos, 0, 30)
        .await
        .unwrap();
    assert_eq!(stored(&storage), [40, 40, 20]);
    wait_until(&mut client, "the cobble back", |c| {
        count_of(c, "default:cobble") == 30
    })
    .await;

    // asking for more than a slot holds takes what it has
    let storage = client
        .logistica()
        .take_from_storage(pos, 2, 30)
        .await
        .unwrap();
    assert_eq!(stored(&storage), [40, 40, 0]);
    wait_until(&mut client, "the wood", |c| {
        count_of(c, "default:wood") == 20
    })
    .await;

    // and an empty slot has nothing to take
    let error = client
        .logistica()
        .take_from_storage(pos, 2, 1)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_mass_storage_shows_a_slot_on_its_front() {
    let mut client = join("front").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();

    let storage = client
        .logistica()
        .set_front_image(pos, Some(1))
        .await
        .unwrap();
    assert_eq!(storage.front_image, Some(1), "{storage:?}");
    // the slot already shown stays shown
    let storage = client
        .logistica()
        .set_front_image(pos, Some(1))
        .await
        .unwrap();
    assert_eq!(storage.front_image, Some(1));
    let storage = client
        .logistica()
        .set_front_image(pos, Some(2))
        .await
        .unwrap();
    assert_eq!(storage.front_image, Some(2));
    let storage = client.logistica().set_front_image(pos, None).await.unwrap();
    assert_eq!(storage.front_image, None);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_mass_storage_takes_swaps_and_gives_back_upgrades() {
    let mut client = join("upgrade").await;
    let network = new_network(&mut client, "").await;
    let pos = network.mass_storage();
    const SILVERIN: &str = "logistica:storage_upgrade_1";
    const DIAMOND: &str = "logistica:storage_upgrade_2";

    // +512 a slot
    let from = give_one(&mut client, SILVERIN).await;
    let storage = client.logistica().add_upgrade(pos, 0, from).await.unwrap();
    assert_eq!(
        storage.upgrades[0].as_deref(),
        Some(SILVERIN),
        "{storage:?}"
    );
    assert_eq!(storage.capacity, 1536);
    wait_until(&mut client, "the upgrade to go", |c| {
        count_of(c, SILVERIN) == 0
    })
    .await;

    // +1024 in its place, and the first back
    let from = give_one(&mut client, DIAMOND).await;
    let storage = client.logistica().swap_upgrade(pos, 0, from).await.unwrap();
    assert_eq!(storage.upgrades[0].as_deref(), Some(DIAMOND), "{storage:?}");
    assert_eq!(storage.capacity, 2048);
    wait_until(&mut client, "the swap", |c| {
        count_of(c, SILVERIN) == 1 && count_of(c, DIAMOND) == 0
    })
    .await;

    // and out
    let storage = client.logistica().remove_upgrade(pos, 0).await.unwrap();
    assert_eq!(storage.upgrades[0], None);
    assert_eq!(storage.capacity, 1024);
    wait_until(&mut client, "the upgrade back", |c| {
        count_of(c, DIAMOND) == 1
    })
    .await;
    let error = client.logistica().remove_upgrade(pos, 0).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_takes_and_gives_back_a_crafting_upgrade() {
    let mut client = join("apupg").await;
    let network = new_network(&mut client, "").await;
    let pos = network.access_point();
    assert_eq!(client.logistica().access_point_upgrade(pos), None);

    let from = give_one(&mut client, AUTOCRAFTING_UPGRADE).await;
    let upgrade = client
        .logistica()
        .add_access_point_upgrade(pos, from)
        .await
        .unwrap();
    assert_eq!(upgrade.as_deref(), Some(AUTOCRAFTING_UPGRADE));
    wait_until(&mut client, "the upgrade to go", |c| {
        count_of(c, AUTOCRAFTING_UPGRADE) == 0
    })
    .await;

    // one at a time
    let from = give_one(&mut client, RECURSIVE_UPGRADE).await;
    let error = client
        .logistica()
        .add_access_point_upgrade(pos, from)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotEmpty)),
        "{error:?}"
    );

    let upgrade = client
        .logistica()
        .remove_access_point_upgrade(pos)
        .await
        .unwrap();
    assert_eq!(upgrade, None);
    wait_until(&mut client, "the upgrade back", |c| {
        count_of(c, AUTOCRAFTING_UPGRADE) == 1
    })
    .await;
    let error = client
        .logistica()
        .remove_access_point_upgrade(pos)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );

    // only a crafting upgrade goes in
    let from = give_one(&mut client, "default:stick").await;
    let error = client
        .logistica()
        .add_access_point_upgrade(pos, from)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

/// Gives the access point of `network` a crafting upgrade, `upgrade`.
async fn upgrade_access_point(client: &mut TestClient, network: &Network, upgrade: &str) {
    let from = give_one(client, upgrade).await;
    client
        .logistica()
        .add_access_point_upgrade(network.access_point(), from)
        .await
        .unwrap();
}

/// Searches the crafting tab for `search` and picks the result for `item`.
async fn show_recipe(
    client: &mut TestClient,
    tab: &CraftingTab,
    search: &str,
    item: &str,
) -> CraftingTab {
    let tab = client
        .logistica()
        .search_recipes(tab, search)
        .await
        .unwrap();
    let index = tab
        .results
        .iter()
        .position(|r| r.item == item)
        .unwrap_or_else(|| panic!("no {item} in {tab:?}"));
    client.logistica().pick_result(&tab, index).await.unwrap()
}

fn shown(tab: &CraftingTab) -> &ShownRecipe {
    tab.recipe
        .as_ref()
        .unwrap_or_else(|| panic!("no recipe shown: {tab:?}"))
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_finds_and_shows_recipes() {
    let mut client = join("recipes").await;
    let network = new_network(&mut client, "").await;
    let pos = network.access_point();
    upgrade_access_point(&mut client, &network, AUTOCRAFTING_UPGRADE).await;

    let tab = client.logistica().open_crafting(pos).await.unwrap();
    assert!(tab.enabled, "{tab:?}");
    assert!(!tab.recursive);
    assert!(tab.recipe.is_none());

    // sticks, from any wood: the network's 20 planks make 20 crafts
    let tab = show_recipe(&mut client, &tab, "default stick", "default:stick").await;
    let recipe = shown(&tab);
    assert_eq!(recipe.description, "Stick");
    assert_eq!(recipe.can_craft, Some(20));
    let wood = recipe.grid.iter().flatten().next().unwrap();
    assert_eq!(
        (wood.item.as_str(), wood.group.as_deref(), wood.have),
        ("default:wood", Some("wood"), true)
    );

    // a torch: the network has no coal, nor sticks
    let tab = show_recipe(&mut client, &tab, "default torch", "default:torch").await;
    let recipe = shown(&tab);
    assert_eq!(recipe.can_craft, Some(0));
    let ingredients: Vec<_> = recipe
        .grid
        .iter()
        .flatten()
        .map(|i| (i.item.as_str(), i.have))
        .collect();
    assert_eq!(
        ingredients,
        [("default:coal_lump", false), ("default:stick", false)]
    );

    // the stick's recipe, from the torch's, and back again
    let slot = recipe
        .grid
        .iter()
        .position(|i| i.as_ref().is_some_and(|i| i.item == "default:stick"))
        .unwrap();
    let tab = client
        .logistica()
        .pick_ingredient(&tab, slot)
        .await
        .unwrap();
    assert_eq!(shown(&tab).description, "Stick");
    let tab = client
        .logistica()
        .step_history(&tab, Step::Back)
        .await
        .unwrap();
    assert_eq!(shown(&tab).description, "Torch");
    assert!(tab.can_go_forward);
    let tab = client
        .logistica()
        .step_history(&tab, Step::Forward)
        .await
        .unwrap();
    assert_eq!(shown(&tab).description, "Stick");

    // a mese crystal has two recipes
    let tab = show_recipe(&mut client, &tab, "mese crystal", "default:mese_crystal").await;
    assert_eq!((shown(&tab).recipe, shown(&tab).recipes), (1, 2));
    let tab = client
        .logistica()
        .turn_recipe(&tab, Step::Forward)
        .await
        .unwrap();
    assert_eq!(shown(&tab).recipe, 2);
    let tab = client
        .logistica()
        .turn_recipe(&tab, Step::Back)
        .await
        .unwrap();
    assert_eq!(shown(&tab).recipe, 1);

    // many results, five to a page
    let tab = client
        .logistica()
        .search_recipes(&tab, "default")
        .await
        .unwrap();
    assert_eq!((tab.page, tab.results.len()), (1, 5));
    assert!(tab.pages > 1, "{tab:?}");
    let tab = client
        .logistica()
        .turn_results(&tab, Step::Forward)
        .await
        .unwrap();
    assert_eq!(tab.page, 2);
    let tab = client
        .logistica()
        .turn_results(&tab, Step::Back)
        .await
        .unwrap();
    assert_eq!(tab.page, 1);

    // and the Main tab, opened again
    let ap = client.logistica().open_access_point(pos).await.unwrap();
    assert_eq!(listed(&ap, "default:cobble"), Some(50), "{ap:?}");
    client.disconnect().await.unwrap();
}

/// How many of `item` the crafting tab's output list holds.
fn output_of(tab: &CraftingTab, item: &str) -> u32 {
    tab.output
        .iter()
        .filter(|s| s.item == item)
        .map(|s| s.count)
        .sum()
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_crafts_from_the_network_and_the_player() {
    let mut client = join("craft").await;
    let network = new_network(&mut client, "").await;
    let pos = network.access_point();
    upgrade_access_point(&mut client, &network, AUTOCRAFTING_UPGRADE).await;

    // sticks from the network's planks, by name: once, then 12 times
    let (tab, crafted) = client
        .logistica()
        .craft(pos, "default:stick", 1)
        .await
        .unwrap();
    assert_eq!(crafted, 1, "{tab:?}");
    assert_eq!(tab.status.as_deref(), Some("Crafted: 1"));
    assert_eq!(output_of(&tab, "default:stick"), 4);
    let (tab, crafted) = client
        .logistica()
        .craft(pos, "default:stick", 12)
        .await
        .unwrap();
    assert_eq!(crafted, 12, "{tab:?}");
    assert_eq!(output_of(&tab, "default:stick"), 52);
    assert_eq!(shown(&tab).can_craft, Some(7));

    // a torch takes coal, which the network lacks; the sticks are in the
    // output list, not the network
    let (tab, crafted) = client
        .logistica()
        .craft(pos, "default:torch", 1)
        .await
        .unwrap();
    assert_eq!(crafted, 0);
    assert_eq!(tab.status.as_deref(), Some("Not enough materials"));

    // with the sticks and coal of the player's own
    let slot = tab
        .output
        .iter()
        .find(|s| s.item == "default:stick")
        .unwrap()
        .slot;
    let tab = client
        .logistica()
        .take_output(&tab, slot, 52)
        .await
        .unwrap();
    assert_eq!(output_of(&tab, "default:stick"), 0);
    wait_until(&mut client, "the sticks", |c| {
        count_of(c, "default:stick") == 52
    })
    .await;
    client
        .send_command("giveme", "default:coal_lump 2")
        .await
        .unwrap();
    wait_until(&mut client, "the coal", |c| {
        count_of(c, "default:coal_lump") == 2
    })
    .await;
    let tab = client
        .logistica()
        .set_use_player_inventory(&tab, true)
        .await
        .unwrap();
    assert!(tab.use_player_inventory);
    let (tab, crafted) = client
        .logistica()
        .craft(pos, "default:torch", 5)
        .await
        .unwrap();
    assert_eq!(crafted, 2, "{tab:?}");
    assert_eq!(output_of(&tab, "default:torch"), 8);
    wait_until(&mut client, "the coal and sticks to go", |c| {
        count_of(c, "default:coal_lump") == 0 && count_of(c, "default:stick") == 50
    })
    .await;

    // nothing it does not know
    let error = client
        .logistica()
        .craft(pos, "default:no_such_thing", 1)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoRecipe)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_an_access_point_crafts_what_a_recipe_lacks_first() {
    let mut client = join("recursive").await;
    let network = new_network(&mut client, "").await;
    let pos = network.access_point();
    upgrade_access_point(&mut client, &network, RECURSIVE_UPGRADE).await;
    let tab = client.logistica().open_crafting(pos).await.unwrap();
    assert!(tab.enabled && tab.recursive, "{tab:?}");

    // a ladder is all sticks, which the network lacks: it has planks
    let tab = show_recipe(
        &mut client,
        &tab,
        "default ladder wood",
        "default:ladder_wood",
    )
    .await;
    assert_eq!(shown(&tab).can_craft, Some(0));
    let tab = client.logistica().check_recursive(&tab).await.unwrap();
    assert!(
        tab.plan[0].starts_with("Will craft: ") && tab.plan[0].ends_with(" x5"),
        "{tab:?}"
    );
    // 7 sticks take 2 planks
    assert!(tab.plan.iter().any(|l| l.starts_with("2x ")), "{tab:?}");

    let tab = client.logistica().craft_recursive(&tab).await.unwrap();
    assert_eq!(tab.plan.len(), 1, "{tab:?}");
    assert!(tab.plan[0].starts_with("Crafted: "), "{tab:?}");
    assert_eq!(output_of(&tab, "default:ladder_wood"), 5);

    // nor does it have coal, which nothing crafts
    let tab = show_recipe(&mut client, &tab, "default torch", "default:torch").await;
    let tab = client.logistica().check_recursive(&tab).await.unwrap();
    assert!(tab.plan[0].starts_with("NOT ENOUGH FOR: "), "{tab:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_wireless_access_pad_is_read_from_the_inventory() {
    let mut client = join("pad").await;
    assert!(client.logistica().pads().is_empty());
    new_network(&mut client, "pad").await;
    wait_until(&mut client, "the pad", |c| {
        count_of(c, WIRELESS_ACCESS_PAD) == 1
    })
    .await;
    let pads = client.logistica().pads();
    assert_eq!(pads.len(), 1, "{pads:?}");
    assert_eq!(pads[0].slot, slot_of(&client, WIRELESS_ACCESS_PAD));
    assert_eq!((pads[0].range, pads[0].synced_to), (250, None));
    client.disconnect().await.unwrap();
}

/// Builds a network with a ready pad for the player, and gives the pad's
/// slot.
async fn network_with_pad(client: &mut TestClient) -> (Network, u32) {
    let network = new_network(client, "pad").await;
    wait_until(client, "the pad", |c| count_of(c, WIRELESS_ACCESS_PAD) == 1).await;
    let slot = slot_of(client, WIRELESS_ACCESS_PAD);
    (network, slot)
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_wireless_access_pad_syncs_to_an_access_point() {
    let mut client = join("padsync").await;
    let (network, slot) = network_with_pad(&mut client).await;
    let ap = network.access_point();

    let pad = client.logistica().sync_pad(slot, ap).await.unwrap();
    assert_eq!(pad.synced_to, Some(ap), "{pad:?}");
    assert_eq!(pad.range, 250);
    // the player is not left sneaking
    assert!(!client.session().held_keys().sneak);

    // a new pad has no range, and does nothing
    client
        .send_command("giveme", WIRELESS_ACCESS_PAD)
        .await
        .unwrap();
    wait_until(&mut client, "the new pad", |c| {
        count_of(c, WIRELESS_ACCESS_PAD) == 2
    })
    .await;
    let new = client
        .logistica()
        .pads()
        .into_iter()
        .find(|p| p.range == 0)
        .unwrap();
    let error = client.logistica().sync_pad(new.slot, ap).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

/// Teleports the player `dz` nodes along z from the network's corner, a
/// node up, and waits to be there.
async fn go_from(client: &mut TestClient, network: &Network, dz: i16) {
    let to = network.at(0, dz);
    client
        .send_command("teleport", &format!("{},{},{}", to.x, to.y + 1, to.z))
        .await
        .unwrap();
    wait_until(client, "the teleport", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| (p.z - f32::from(to.z)).abs() < 1.0)
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_wireless_access_pad_opens_its_access_point_from_afar() {
    let mut client = join("padopen").await;
    let (network, slot) = network_with_pad(&mut client).await;
    let ap = network.access_point();
    client.logistica().sync_pad(slot, ap).await.unwrap();

    // 100 nodes away, with the access point far out of sight
    go_from(&mut client, &network, 100).await;
    let opened = client
        .logistica()
        .open_access_point_with_pad(slot)
        .await
        .unwrap();
    assert_eq!(opened.pos, ap);
    assert_eq!(listed(&opened, "default:cobble"), Some(50), "{opened:?}");
    // and take from it
    let opened = client
        .logistica()
        .take(&opened, "default:dirt", 5)
        .await
        .unwrap();
    assert_eq!(listed(&opened, "default:dirt"), Some(25));

    // crafting through a pad takes a synchronized recursive upgrade
    let tab = client
        .logistica()
        .open_crafting_with_pad(slot)
        .await
        .unwrap();
    assert!(!tab.enabled, "{tab:?}");

    // out of range
    go_from(&mut client, &network, 300).await;
    let error = client
        .logistica()
        .open_access_point_with_pad(slot)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );
    client.disconnect().await.unwrap();
}

impl Network {
    fn upgrader(&self) -> V3s16 {
        self.at(1, 3)
    }
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_wireless_upgrader_gives_a_pad_range_and_synchronizes_an_upgrade() {
    let mut client = join("upgrader").await;
    let network = new_network(&mut client, "").await;
    let upgrader = network.upgrader();
    wait_until(&mut client, "the upgrader", |c| {
        node_at(c, upgrader).as_deref() == Some("logistica:wireless_synchronizer")
    })
    .await;

    // a new pad, in easy mode: frequencies only
    let slot = give_one(&mut client, WIRELESS_ACCESS_PAD).await;
    let error = client
        .logistica()
        .use_wireless_upgrader(upgrader, slot)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NoItem)),
        "{error:?}"
    );
    client
        .send_command("giveme", &format!("{WIRELESS_CRYSTAL} 6"))
        .await
        .unwrap();
    wait_until(&mut client, "the crystals", |c| {
        count_of(c, WIRELESS_CRYSTAL) == 6
    })
    .await;
    let upgraded = client
        .logistica()
        .use_wireless_upgrader(upgrader, slot)
        .await
        .unwrap();
    assert_eq!(pad(slot, &upgraded).map(|p| p.range), Some(250));
    assert_eq!(client.logistica().pads()[0].range, 250);
    assert_eq!(count_of(&client, WIRELESS_CRYSTAL), 4);

    // a recursive upgrade, in hard mode, takes two rounds
    let from = give_one(&mut client, RECURSIVE_UPGRADE).await;
    for expected in [Synchronization::Partial, Synchronization::Full] {
        let upgraded = client
            .logistica()
            .use_wireless_upgrader(upgrader, from)
            .await
            .unwrap();
        assert_eq!(synchronization(&upgraded), Some(expected));
    }
    assert_eq!(count_of(&client, WIRELESS_CRYSTAL), 0);
    client
        .send_command("giveme", &format!("{WIRELESS_CRYSTAL} 2"))
        .await
        .unwrap();
    wait_until(&mut client, "more crystals", |c| {
        count_of(c, WIRELESS_CRYSTAL) == 2
    })
    .await;
    let error = client
        .logistica()
        .use_wireless_upgrader(upgrader, from)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Mod(ModError::NotAvailable)),
        "{error:?}"
    );

    // and with it, the access point crafts through the pad
    let ap = network.access_point();
    client
        .logistica()
        .add_access_point_upgrade(ap, from)
        .await
        .unwrap();
    client.logistica().sync_pad(slot, ap).await.unwrap();
    let tab = client
        .logistica()
        .open_crafting_with_pad(slot)
        .await
        .unwrap();
    assert!(tab.enabled && tab.recursive, "{tab:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_requester_fills_the_list_it_is_set_to() {
    let mut client = join("fuel").await;
    let network = new_network(&mut client, "furnace").await;
    let pos = network.requester();

    let requester = client
        .logistica()
        .set_requester_target_list(pos, "fuel")
        .await
        .unwrap();
    assert_eq!(requester.target_list, "fuel");
    client.send_command("giveme", "default:wood").await.unwrap();
    wait_until(&mut client, "the wood", |c| {
        count_of(c, "default:wood") == 1
    })
    .await;
    let from = slot_of(&client, "default:wood");
    client
        .logistica()
        .set_request(pos, 0, Some(from), 3)
        .await
        .unwrap();
    client
        .logistica()
        .set_requester_on(pos, true)
        .await
        .unwrap();
    let furnace = network.target();
    wait_until(&mut client, "the fuel", |c| {
        held(c, furnace, "fuel", "default:wood") == 3
    })
    .await;
    assert_eq!(held(&client, furnace, "src", "default:wood"), 0);
    client.disconnect().await.unwrap();
}

/// Places the item in slot `slot` of the player's hotbar at `at`, on the
/// ground, and waits for the server to have put it there.
async fn place_at(client: &mut TestClient, slot: u32, at: V3s16, node: &str) {
    assert!(slot < 8, "{node} is not in the hotbar");
    client
        .set_wield_index(u16::try_from(slot).unwrap())
        .await
        .unwrap();
    let under = V3s16 { y: at.y - 1, ..at };
    client.place(under, at).await.unwrap();
    wait_until(client, node, |c| node_at(c, at).as_deref() == Some(node)).await;
}

/// Reads events for `time`, sending nothing.
async fn idle(client: &mut TestClient, time: Duration) {
    let _ = timeout(time, async {
        loop {
            client.next_event().await.unwrap().unwrap();
        }
    })
    .await;
}

/// Moves `count` from slot `from` of the player's main list to slot `to`
/// of list `list` of the node at `pos`.
async fn put_in(client: &mut TestClient, from: u32, pos: V3s16, list: &str, to: u32, count: u16) {
    let action = InventoryAction::Move {
        count,
        from: InventoryLocation::CurrentPlayer,
        from_list: "main".to_string(),
        from_index: from,
        to: InventoryLocation::NodeMeta(pos),
        to_list: list.to_string(),
        to_index: to,
    };
    client.inventory_action(action).await.unwrap();
}

#[tokio::test]
#[ignore = "needs the logistica server from docker/mods-test"]
async fn live_a_network_the_player_builds_works() {
    let mut client = join("build").await;
    // away from the networks the test mod builds, and from earlier runs
    // (Windows clocks tick in 100 ns, so micros, not nanos)
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    let corner = V3s16 {
        x: -170,
        y: 9,
        z: -150 - 8 * i16::try_from(micros % 200).unwrap(),
    };
    let network = Network { corner };
    let stand = network.at(2, 3);
    client
        .send_command("teleport", &format!("{},{},{}", stand.x, stand.y, stand.z))
        .await
        .unwrap();
    wait_until(&mut client, "the ground", |c| {
        (0..5).all(|dx| {
            (0..3).all(|dz| {
                let at = network.at(dx, dz);
                let ground = node_at(c, V3s16 { y: at.y - 1, ..at });
                ground.is_some_and(|g| g != "air") && node_at(c, at).as_deref() == Some("air")
            })
        })
    })
    .await;

    // machines along z 1, a cable along z 2, and the chest the requester
    // fills at z 0: placed from z 3, the requester faces the player, so
    // fills what is behind it. The controller goes last, so the network
    // forms around the mass storage and starts its demand.
    //
    // Luanti drops chat commands sent faster than its limit (by default 8
    // in 10 seconds, but fewer at once), so the cables come in one command,
    // and the test pauses for the server to take more.
    let chest = network.at(3, 0);
    let requester = network.requester();
    let ap = network.access_point();
    let storage = network.mass_storage();
    let supplier = network.at(4, 1);
    for (at, node) in [
        (chest, "default:chest"),
        (requester, "logistica:requester_stack"),
        (ap, "logistica:access_point"),
        (storage, "logistica:mass_storage_basic"),
        (supplier, "logistica:passive_supplier"),
    ] {
        let slot = give_one(&mut client, node).await;
        place_at(&mut client, slot, at, node).await;
    }
    idle(&mut client, Duration::from_secs(4)).await;
    let cable = "logistica:optic_cable";
    client
        .send_command("giveme", &format!("{cable} 4"))
        .await
        .unwrap();
    wait_until(&mut client, "the cables", |c| count_of(c, cable) == 4).await;
    let slot = slot_of(&client, cable);
    for dx in 1..5 {
        place_at(&mut client, slot, network.at(dx, 2), cable).await;
    }
    let controller = "logistica:simple_controller";
    let slot = give_one(&mut client, controller).await;
    place_at(&mut client, slot, network.at(0, 2), controller).await;

    // the supplier offers 30 cobble and 10 apples; the player keeps one of
    // each, to show the mass storage and the requester which item
    idle(&mut client, Duration::from_secs(4)).await;
    for (to, item, count) in [(0, "default:cobble", 30), (1, "default:apple", 10)] {
        client
            .send_command("giveme", &format!("{item} {}", count + 1))
            .await
            .unwrap();
        wait_until(&mut client, item, |c| count_of(c, item) == count + 1).await;
        let from = slot_of(&client, item);
        put_in(
            &mut client,
            from,
            supplier,
            "main",
            to,
            u16::try_from(count).unwrap(),
        )
        .await;
        wait_until(&mut client, "the supplier", |c| {
            held(c, supplier, "main", item) == count
        })
        .await;
    }
    let opened = client.logistica().open_access_point(ap).await.unwrap();
    assert_eq!(listed(&opened, "default:cobble"), Some(30), "{opened:?}");
    assert_eq!(listed(&opened, "default:apple"), Some(10), "{opened:?}");

    // the mass storage pulls the 10 cobble it demands
    let from = slot_of(&client, "default:cobble");
    client
        .logistica()
        .set_storage_item(storage, 0, from)
        .await
        .unwrap();
    let settings = SlotSettings {
        reserve: 0,
        demand: 10,
        demand_crafting: false,
    };
    client
        .logistica()
        .set_storage_slot(storage, 0, settings)
        .await
        .unwrap();
    wait_until(&mut client, "the cobble", |c| {
        mass_storage(storage, c.session().world().metadata(storage).unwrap())
            .unwrap()
            .slots[0]
            .count
            == 10
    })
    .await;

    // and the requester keeps 5 apples in the chest
    let from = slot_of(&client, "default:apple");
    client
        .logistica()
        .set_request(requester, 0, Some(from), 5)
        .await
        .unwrap();
    client
        .logistica()
        .set_requester_on(requester, true)
        .await
        .unwrap();
    wait_until(&mut client, "the apples", |c| {
        held(c, chest, "main", "default:apple") == 5
    })
    .await;
    client.disconnect().await.unwrap();
}
