//! Tests against `3d_armor`: need the `armor` server from `docker/mods-test`,
//! and for the last one the `armor-ui` server, with `unified_inventory`.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test armor -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::mods::ModError;
use ferris_luanti_session::mods::armor::{ARMOR_LIST, armor_button, armor_tab, inventory_name};
use ferris_luanti_session::session::{Config, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

const HELMET: &str = "3d_armor:helmet_steel";
const CHESTPLATE: &str = "3d_armor:chestplate_steel";
const BOOTS: &str = "3d_armor:boots_steel";
const DIAMOND_BOOTS: &str = "3d_armor:boots_diamond";
const OTHER_HELMET: &str = "3d_armor:helmet_wood";

async fn join(tag: &str) -> TestClient {
    join_at(
        "FERRIS_LUANTI_ARMOR_SERVER",
        "127.0.0.1:30013",
        tag,
        |form| armor_tab(form).is_some(),
    )
    .await
}

/// Joins the server at the address in `variable` (or `default`) as a new
/// player, and returns it with the player's name.
async fn connect_to(variable: &str, default: &str, tag: &str) -> (TestClient, String) {
    let server = std::env::var(variable).unwrap_or_else(|_| default.to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("{tag}{}", nanos % 1_000_000_000);
    let mut config = Config::new(&name);
    config.media = MediaPolicy::None;
    config.view_range = 1;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/mods-test running?");
    client.wait_ready().await.unwrap();
    (client, name)
}

/// Joins the server at the address in `variable` (or `default`) and waits
/// for the armor inventory and the inventory form that `ready` accepts.
async fn join_at(
    variable: &str,
    default: &str,
    tag: &str,
    ready: impl Fn(&str) -> bool,
) -> TestClient {
    let (mut client, name) = connect_to(variable, default, tag).await;
    let armor = inventory_name(&name);
    wait_until(&mut client, |c| {
        let session = c.session();
        // the armor inventory is sent empty first, and with its list after
        session
            .detached_inventory(&armor)
            .is_some_and(|i| i.list(ARMOR_LIST).is_some())
            && session.inventory().list("main").is_some()
            && session.inventory_formspec().is_some_and(&ready)
    })
    .await;
    client
}

async fn wait_until(client: &mut TestClient, mut done: impl FnMut(&TestClient) -> bool) {
    timeout(Duration::from_secs(30), async {
        while !done(client) {
            client.next_event().await.unwrap().expect("closed");
        }
    })
    .await
    .expect("timed out");
}

fn carries(client: &TestClient, item: &str) -> bool {
    client
        .session()
        .inventory()
        .list("main")
        .is_some_and(|l| l.items.iter().any(|s| !s.is_empty() && s.name == item))
}

async fn give(client: &mut TestClient, item: &str) {
    client.send_command("giveme", item).await.unwrap();
    wait_until(client, |c| carries(c, item)).await;
}

fn refused(error: ClientError) -> ModError {
    match error {
        ClientError::Mod(e) => e,
        other => panic!("not a mod error: {other:?}"),
    }
}

#[tokio::test]
#[ignore = "needs the armor server from docker/mods-test"]
async fn live_pieces_are_put_on_and_taken_off_and_the_totals_follow() {
    let mut client = join("wear").await;
    let timing = ReplyTiming::default();
    give(&mut client, HELMET).await;
    give(&mut client, CHESTPLATE).await;
    assert!(client.armor().worn().unwrap().is_empty());
    let bare = client.armor().stats(timing).await.unwrap();
    assert_eq!(bare.level, 0.0);

    client.armor().equip(HELMET, timing).await.unwrap();
    let worn = client.armor().worn().unwrap();
    assert_eq!(worn.len(), 1);
    assert_eq!(worn[0].item, HELMET);
    assert!(!carries(&client, HELMET), "it left the inventory");
    let helmet = client.armor().stats(timing).await.unwrap();
    assert!(helmet.level > bare.level, "{helmet:?}");

    client.armor().equip(CHESTPLATE, timing).await.unwrap();
    assert_eq!(client.armor().worn().unwrap().len(), 2);
    // each in the slot of its part of the body, whichever are free before it
    give(&mut client, BOOTS).await;
    client.armor().equip(BOOTS, timing).await.unwrap();
    let slots: Vec<_> = client
        .armor()
        .worn()
        .unwrap()
        .into_iter()
        .map(|w| (w.slot, w.item))
        .collect();
    assert_eq!(
        slots,
        vec![
            (0, HELMET.to_string()),
            (1, CHESTPLATE.to_string()),
            (3, BOOTS.to_string())
        ]
    );
    client.armor().unequip(BOOTS, timing).await.unwrap();
    let both = client.armor().stats(timing).await.unwrap();
    assert!(both.level > helmet.level, "{both:?}");

    client.armor().unequip(HELMET, timing).await.unwrap();
    let worn = client.armor().worn().unwrap();
    assert_eq!(worn.len(), 1);
    assert_eq!(worn[0].item, CHESTPLATE);
    assert!(carries(&client, HELMET), "it came back to the inventory");
    let chest = client.armor().stats(timing).await.unwrap();
    assert!(chest.level < both.level && chest.level > bare.level);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the armor server from docker/mods-test"]
async fn live_what_cannot_be_done_is_said() {
    let mut client = join("refuse").await;
    let timing = ReplyTiming {
        limit: Duration::from_secs(2),
        ..ReplyTiming::default()
    };
    // not carried, and not worn
    let e = client.armor().equip(HELMET, timing).await.unwrap_err();
    assert_eq!(refused(e), ModError::NoItem);
    let e = client.armor().unequip(HELMET, timing).await.unwrap_err();
    assert_eq!(refused(e), ModError::NoItem);
    // the mod allows one piece for each part of the body: the slot for the
    // head is taken, and the second helmet stays in the inventory
    give(&mut client, HELMET).await;
    give(&mut client, OTHER_HELMET).await;
    client.armor().equip(HELMET, timing).await.unwrap();
    let e = client
        .armor()
        .equip(OTHER_HELMET, timing)
        .await
        .unwrap_err();
    assert_eq!(refused(e), ModError::NoRoom);
    assert!(carries(&client, OTHER_HELMET));
    assert_eq!(client.armor().worn().unwrap().len(), 1);
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the armor server from docker/mods-test"]
async fn live_reading_the_totals_leaves_the_inventory_page_as_it_was() {
    let mut client = join("page").await;
    let before = armor_tab(client.session().inventory_formspec().unwrap()).unwrap();
    client.armor().stats(ReplyTiming::default()).await.unwrap();
    // the page is put back as the next events arrive
    wait_until(&mut client, |c| {
        armor_tab(c.session().inventory_formspec().unwrap()).is_some_and(|t| t.open == before.open)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the armor-ui server from docker/mods-test"]
async fn live_the_totals_are_read_from_unified_inventorys_page_too() {
    let mut client = join_at(
        "FERRIS_LUANTI_ARMOR_UI_SERVER",
        "127.0.0.1:30014",
        "ui",
        |form| armor_button(form).is_some(),
    )
    .await;
    let timing = ReplyTiming::default();
    give(&mut client, HELMET).await;
    let bare = client.armor().stats(timing).await.unwrap();
    assert_eq!(bare.level, 0.0);
    client.armor().equip(HELMET, timing).await.unwrap();
    assert_eq!(client.armor().worn().unwrap().len(), 1);
    // the page was left open, so the server brings its figures up to date
    let helmet = client.armor().stats(timing).await.unwrap();
    assert!(helmet.level > bare.level, "{helmet:?}");
    client.armor().unequip(HELMET, timing).await.unwrap();
    assert!(client.armor().worn().unwrap().is_empty());
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3-armor server from docker/mods-test"]
async fn live_under_i3_pieces_go_to_their_slots_and_the_bars_are_read() {
    let mut client = join_at(
        "FERRIS_LUANTI_I3_ARMOR_SERVER",
        "127.0.0.1:30016",
        "i3a",
        |form| armor_button(form) == Some("btn_armor"),
    )
    .await;
    let timing = ReplyTiming::default();
    give(&mut client, HELMET).await;
    give(&mut client, DIAMOND_BOOTS).await;
    let bare = client.armor().stats(timing).await.unwrap();
    assert_eq!((bare.level, bare.heal, bare.fire), (0.0, 0.0, None));
    // the boots are not turned away from the first slot, which is the head's
    client.armor().equip(DIAMOND_BOOTS, timing).await.unwrap();
    client.armor().equip(HELMET, timing).await.unwrap();
    let slots: Vec<_> = client
        .armor()
        .worn()
        .unwrap()
        .into_iter()
        .map(|w| (w.slot, w.item))
        .collect();
    assert_eq!(
        slots,
        vec![(0, HELMET.to_string()), (3, DIAMOND_BOOTS.to_string())]
    );
    // the figures are what the mod's definitions say: the steel helmet
    // protects 10 and heals 0, the diamond boots 15 and 12 (`armor_steel`
    // and `armor_diamond`), which also shows the scales of the bars are right
    let both = client.armor().stats(timing).await.unwrap();
    assert_eq!((both.level, both.heal), (25.0, 12.0), "{both:?}");
    client.armor().unequip(DIAMOND_BOOTS, timing).await.unwrap();
    let helmet = client.armor().stats(timing).await.unwrap();
    assert_eq!((helmet.level, helmet.heal), (10.0, 0.0), "{helmet:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3 server from docker/mods-test"]
async fn live_under_i3_without_the_mod_there_is_no_armor() {
    let (mut client, _) = connect_to("FERRIS_LUANTI_I3_SERVER", "127.0.0.1:30015", "i3n").await;
    wait_until(&mut client, |c| {
        let form = c.session().inventory_formspec();
        form.is_some_and(|f| armor_button(f).is_some())
    })
    .await;
    // the armor inventory never comes
    assert_eq!(client.armor().worn(), Err(ModError::NotAvailable));
    let e = client
        .armor()
        .stats(ReplyTiming::default())
        .await
        .unwrap_err();
    assert_eq!(refused(e), ModError::NotAvailable);
    client.disconnect().await.unwrap();
}
