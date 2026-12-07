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
