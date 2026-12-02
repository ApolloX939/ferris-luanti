//! Tests against Skyblock: Zero: need the server from `docker/skyblock-test`.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test skyblock -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_session::client::Client;
use ferris_luanti_session::session::{Config, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

/// The names the game's inventory form gives to what it shows.
struct Names {
    search_box: bool,
    categories: Vec<String>,
    /// Items on buttons, with the buttons' names.
    items: Vec<(String, String)>,
}

fn names(form: &str) -> Names {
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
    let mut found = Names {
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

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_a_client_joins_and_is_given_the_games_inventory() {
    let server = std::env::var("FERRIS_LUANTI_SKYBLOCK_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30020".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("sky{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 1;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/skyblock-test running?");
    client.wait_ready().await.unwrap();
    timeout(Duration::from_secs(30), async {
        while !client
            .session()
            .inventory_formspec()
            .is_some_and(|f| names(f).search_box)
        {
            client.next_event().await.unwrap().expect("closed");
        }
    })
    .await
    .expect("the inventory form never came");

    let found = names(client.session().inventory_formspec().unwrap());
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

use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::mods::sbz_ui::item_list;
use ferris_luanti_session::mods::{Ingredient, ModError};
use ferris_luanti_session::session::Event;

type TestClient = Client<SrpLogin>;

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
    timeout(Duration::from_secs(30), async {
        while !client
            .session()
            .inventory_formspec()
            .is_some_and(|f| item_list(f).is_some())
        {
            client.next_event().await.unwrap().expect("closed");
        }
    })
    .await
    .expect("the inventory form never came");
    client
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_items_are_searched_for_across_pages() {
    let mut client = join("search").await;
    let timing = ReplyTiming::default();
    let found = client.sbz_ui().search_items("stone", timing).await.unwrap();
    assert!(
        found.contains(&"sbz_resources:stone".to_string()),
        "{found:?}"
    );
    // everything, which takes several pages of 72
    let all = client.sbz_ui().search_items("", timing).await.unwrap();
    assert!(all.len() > 300, "{}", all.len());
    assert!(all.contains(&"sbz_resources:stone".to_string()));
    assert!(all.len() > found.len());
    // the same search again, and one that finds nothing
    let again = client.sbz_ui().search_items("stone", timing).await.unwrap();
    assert_eq!(again, found);
    let none = client
        .sbz_ui()
        .search_items("no_such_item_zzz", timing)
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_recipes_and_usages_are_read_and_announced() {
    let mut client = join("recipes").await;
    let timing = ReplyTiming::default();
    let stone = client
        .sbz_ui()
        .recipes("sbz_resources:stone", timing)
        .await
        .unwrap();
    assert!(stone.len() > 1, "{stone:?}");
    assert!(stone.iter().all(|r| r.output.0 == "sbz_resources:stone"));
    // compressing takes eight rock in its one cell
    let compressing = stone.iter().find(|r| r.method == "Compressing");
    let cells = &compressing.expect("no compressing recipe").ingredients;
    let rock = Ingredient::Item("sbz_resources:rock".into());
    assert_eq!(cells, &vec![Some((rock, 8))], "{stone:?}");
    // the read is announced, for a recorder. The game sends events all the
    // time, so this looks for the one and not for a pause
    let announced = timeout(Duration::from_secs(5), async {
        loop {
            let event = client.next_event().await.unwrap().expect("closed");
            if let Event::RecipesRead { item, recipes } = event {
                return (item, recipes);
            }
        }
    })
    .await
    .expect("not announced");
    assert_eq!(announced, ("sbz_resources:stone".to_string(), stone));

    // what an item goes into, after recipes: the page is turned round
    let used = client
        .sbz_ui()
        .usages("sbz_resources:rock", timing)
        .await
        .unwrap();
    assert!(!used.is_empty());
    assert!(
        used.iter().any(|r| r.output.0 == "sbz_resources:stone"),
        "{used:?}"
    );
    // and recipes again, from the page that shows usages
    let again = client
        .sbz_ui()
        .recipes("sbz_resources:rock", timing)
        .await
        .unwrap();
    assert!(
        again.iter().all(|r| r.output.0 == "sbz_resources:rock"),
        "{again:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the Skyblock: Zero server from docker/skyblock-test"]
async fn live_what_is_not_listed_is_said_and_many_recipes_are_collected() {
    let mut client = join("collect").await;
    let timing = ReplyTiming::default();
    let e = client.sbz_ui().recipes("no_mod:no_item", timing).await;
    assert!(
        matches!(
            e,
            Err(ferris_luanti_session::client::ClientError::Mod(
                ModError::NoItem
            ))
        ),
        "{e:?}"
    );
    // nothing makes the rift, and the page that says so is not a recipe
    let none = client
        .sbz_ui()
        .recipes("sbz_abyss:abyssal_rift", timing)
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    let collected = client
        .sbz_ui()
        .collect_recipes(|item| item != "sbz_resources:stone", timing)
        .await
        .unwrap();
    let names: Vec<_> = collected.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["sbz_resources:stone"]);
    assert!(collected[0].1.len() > 1);
    client.disconnect().await.unwrap();
}
