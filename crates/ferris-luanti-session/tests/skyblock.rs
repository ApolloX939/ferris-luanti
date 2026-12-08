//! Tests against Skyblock: Zero: need the server from `docker/skyblock-test`,
//! which takes half a minute or so to load. A new player stands on the Core,
//! the only node there is, with nothing but space around it.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test skyblock -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::message::PointedThing;
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::path::{PathOptions, feet_node};
use ferris_luanti_session::session::{Config, Event, MediaPolicy, Session};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::{sleep, timeout};

type TestClient = Client<SrpLogin>;

/// Where the Core is.
const CORE: V3s16 = V3s16 { x: 0, y: 0, z: 0 };

const QUESTBOOK: &str = "sbz_progression:questbook";
const BLOB: &str = "sbz_resources:matter_blob";
/// The tool that digs matter, which a bare hand cannot.
const ANNIHILATOR: &str = "sbz_resources:matter_annihilator";

/// A new player, once it is standing on the Core with its inventory.
async fn join(tag: &str) -> TestClient {
    let server = std::env::var("FERRIS_LUANTI_SKYBLOCK_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30020".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 1;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/skyblock-test running?");
    client.wait_ready().await.unwrap();
    wait_until(&mut client, "the Core and the inventory", |s| {
        s.world().node(CORE).is_some()
            && s.player().position().is_some()
            && s.inventory_formspec().is_some()
            && count(s, QUESTBOOK) == 1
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

/// The next form the server shows that is named `name`.
async fn shown(client: &mut TestClient, name: &str) -> String {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Event::ShowFormspec { formname, formspec }) =
                client.next_event().await.unwrap()
                && formname == name
            {
                return formspec;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the form {name} was not shown"))
}

/// How many of `item` the player's main list holds.
fn count(session: &Session<SrpLogin>, item: &str) -> u32 {
    session.inventory().list("main").map_or(0, |list| {
        list.items
            .iter()
            .filter(|s| s.name == item)
            .map(|s| u32::from(s.count))
            .sum()
    })
}

fn is(session: &Session<SrpLogin>, at: V3s16, name: &str) -> bool {
    session
        .world()
        .node(at)
        .is_some_and(|n| session.node_name(n.content) == Some(name))
}

/// What the game's inventory form shows.
struct Shown {
    search_box: bool,
    categories: Vec<String>,
    /// Items on buttons, with the buttons' names.
    items: Vec<(String, String)>,
}

fn read(form: &str) -> Shown {
    fn walk<'a>(elements: &'a [Element], into: &mut Vec<&'a Element>) {
        for element in elements {
            match element {
                Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                    walk(elements, into);
                }
                other => into.push(other),
            }
        }
    }
    let form = Formspec::parse(form);
    let mut elements = Vec::new();
    walk(&form.elements, &mut elements);
    let mut found = Shown {
        search_box: false,
        categories: Vec::new(),
        items: Vec::new(),
    };
    for element in elements {
        match element {
            Element::Field { name, .. } if name == "searchbox" => found.search_box = true,
            Element::ItemImageButton { item, name, .. } => {
                if name.starts_with("category_") {
                    found.categories.push(name.clone());
                } else {
                    found.items.push((item.clone(), name.clone()));
                }
            }
            _ => {}
        }
    }
    found
}

fn listed(session: &Session<SrpLogin>) -> Vec<String> {
    let shown = read(session.inventory_formspec().unwrap());
    shown.items.into_iter().map(|(item, _)| item).collect()
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_a_client_joins_and_is_given_the_games_inventory() {
    let mut client = join("sky").await;
    let found = read(client.session().inventory_formspec().unwrap());
    assert!(found.search_box);
    assert!(
        found.categories.contains(&"category_nodes".to_string()),
        "{:?}",
        found.categories
    );
    // the game builds its form with Flow, which names a button it was not
    // given a name for by its place: `_#` and a number in hexadecimal
    assert!(found.items.len() > 20, "{}", found.items.len());
    assert!(
        found
            .items
            .iter()
            .all(|(item, name)| item.contains(':') && name.starts_with("_#")),
        "{:?}",
        &found.items[..found.items.len().min(5)]
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_the_inventory_form_is_answered() {
    let mut client = join("forms").await;
    let everything = listed(client.session());

    // a button: the list becomes that of one category
    let form = client.session().inventory_formspec().unwrap().to_string();
    let press = client
        .session()
        .open_form(&form)
        .press("category_nodes")
        .unwrap();
    client.send_form_fields("", &press).await.unwrap();
    wait_until(&mut client, "the nodes", |s| listed(s) != everything).await;

    // a text field, entered
    let form = client.session().inventory_formspec().unwrap().to_string();
    let mut form = client.session().open_form(&form);
    assert!(form.set_text("searchbox", "emitter"));
    let entered = form.enter("searchbox").unwrap();
    client.send_form_fields("", &entered).await.unwrap();
    wait_until(&mut client, "what the search finds", |s| {
        let items = listed(s);
        !items.is_empty() && items.iter().all(|item| item.contains("emit"))
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_the_questbook_is_opened_and_searched() {
    let mut client = join("quest").await;
    client.wield_item(QUESTBOOK).await.unwrap();
    client.use_item(PointedThing::Nothing).await.unwrap();
    let book = shown(&mut client, "questbook:main").await;

    let quests = |form: &str| {
        Formspec::parse(form)
            .elements
            .iter()
            .find_map(|e| match e {
                Element::Table { name, cells, .. } if name == "quest_list" => Some(cells.clone()),
                _ => None,
            })
            .expect("no list of quests")
    };
    let all = quests(&book);

    let mut form = client.session().open_form(&book);
    assert!(form.set_text("search", "navigating"));
    let search = form.press("dummybutton").unwrap();
    client
        .send_form_fields("questbook:main", &search)
        .await
        .unwrap();
    let found = quests(&shown(&mut client, "questbook:main").await);
    assert!(found.len() < all.len(), "{} of {}", found.len(), all.len());
    assert!(found.iter().any(|c| c.contains("Navigating")), "{found:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_punching_the_core_gives_what_it_makes() {
    let mut client = join("punch").await;
    // one of three, by chance
    let gifts = |s: &Session<SrpLogin>| {
        ["core_dust", "matter_dust", "charged_particle"]
            .iter()
            .map(|name| count(s, &format!("sbz_resources:{name}")))
            .sum::<u32>()
    };
    assert_eq!(gifts(client.session()), 0);
    client.punch_node(CORE).await.unwrap();
    wait_until(&mut client, "what the Core makes", |s| gifts(s) == 1).await;
    client.disconnect().await.unwrap();
}

/// A bridge is built out from the Core, walked and dug away again, which
/// leaves the world as it was for the next run.
#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_a_bridge_is_placed_walked_and_dug() {
    let mut client = join("bridge").await;
    client
        .send_command("giveme", &format!("{BLOB} 3"))
        .await
        .unwrap();
    wait_until(&mut client, "the blobs", |s| count(s, BLOB) == 3).await;
    client.wield_item(BLOB).await.unwrap();

    let at = |x| V3s16 { x, y: 0, z: 0 };
    for x in 1..=3 {
        // right-clicking the Core works it, so a player sneaks to build on it
        client.place_sneaking(at(x - 1), at(x)).await.unwrap();
        wait_until(&mut client, "the blob placed", |s| is(s, at(x), BLOB)).await;
    }
    wait_until(&mut client, "the blobs used", |s| count(s, BLOB) == 0).await;

    // the game's own physics (its step up, its sneak glitch) and ours agree:
    // the server never puts the player back
    for end in [3, 0] {
        let to = V3s16 { x: end, y: 1, z: 0 };
        client
            .go_to(to, &PathOptions::default(), Duration::from_secs(20))
            .await
            .unwrap();
        let settled = timeout(Duration::from_secs(2), async {
            loop {
                if let Some(Event::Moved { position, .. }) = client.next_event().await.unwrap() {
                    panic!("the server moved the player to {position:?}");
                }
            }
        })
        .await;
        assert!(settled.is_err());
        let position = client.session().player().position().unwrap();
        assert_eq!(feet_node(position), Some(to), "{position:?}");
    }

    client.send_command("giveme", ANNIHILATOR).await.unwrap();
    wait_until(&mut client, "the annihilator", |s| {
        count(s, ANNIHILATOR) == 1
    })
    .await;
    client.wield_item(ANNIHILATOR).await.unwrap();
    for x in (1..=3).rev() {
        let params = client.dig(at(x)).await.unwrap();
        wait_until(&mut client, "the blob dug", |s| is(s, at(x), "air")).await;
        // the server wants a moment between digs
        sleep(Duration::from_secs_f32(params.time)).await;
    }
    wait_until(&mut client, "the blobs back", |s| count(s, BLOB) == 3).await;
    client.disconnect().await.unwrap();
}
