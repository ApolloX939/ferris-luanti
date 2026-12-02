//! Tests against `i3`: need the `i3` server from `docker/mods-test`.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test i3 -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_session::client::{Client, ClientError};
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::mods::i3::item_list;
use ferris_luanti_session::mods::{Ingredient, ModError};
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

async fn join(tag: &str) -> TestClient {
    let server =
        std::env::var("FERRIS_LUANTI_I3_SERVER").unwrap_or_else(|_| "127.0.0.1:30015".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 1;
    // i3 shows a form that kicks to a client that reads less than 6
    config.formspec_version = 6;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/mods-test running?");
    client.wait_ready().await.unwrap();
    wait_until(&mut client, |c| {
        c.session()
            .inventory_formspec()
            .is_some_and(|f| item_list(f).is_some())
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

#[tokio::test]
#[ignore = "needs the i3 server"]
async fn live_items_are_searched_for_across_pages() {
    let mut client = join("search").await;
    let timing = ReplyTiming::default();
    let picks = client.i3().search_items("pick_", timing).await.unwrap();
    assert!(
        picks.contains(&"default:pick_wood".to_string()),
        "{picks:?}"
    );
    // everything, which takes several pages
    let all = client.i3().search_items("", timing).await.unwrap();
    assert!(all.len() > 200, "{}", all.len());
    assert!(all.contains(&"default:stone".to_string()));
    // the list was left on a page that can be searched again
    let again = client.i3().search_items("pick_", timing).await.unwrap();
    assert_eq!(again, picks);
    let none = client
        .i3()
        .search_items("no_such_item", timing)
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3 server"]
async fn live_recipes_and_usages_are_read_and_announced() {
    let mut client = join("recipes").await;
    let timing = ReplyTiming::default();
    let group = |name: &str| Some(Ingredient::Group(name.into()));
    let recipes = client
        .i3()
        .recipes("default:pick_wood", timing)
        .await
        .unwrap();
    assert_eq!(recipes.len(), 1, "{recipes:?}");
    let pick = &recipes[0];
    assert_eq!(pick.method, "Crafting");
    assert_eq!(pick.output, ("default:pick_wood".to_string(), 1));
    assert_eq!(pick.width, 3);
    assert_eq!(
        pick.ingredients,
        vec![
            group("wood"),
            group("wood"),
            group("wood"),
            None,
            group("stick"),
            None,
            None,
            group("stick"),
            None
        ]
    );
    // the read is announced, for a recorder
    let mut announced = None;
    while let Ok(Ok(Some(event))) = timeout(Duration::from_millis(500), client.next_event()).await {
        if let Event::RecipesRead { item, recipes } = event {
            announced = Some((item, recipes));
        }
    }
    assert_eq!(announced, Some(("default:pick_wood".to_string(), recipes)));

    // several ways to make something, of several kinds
    let stone = client.i3().recipes("default:stone", timing).await.unwrap();
    assert!(stone.len() > 1, "{stone:?}");
    assert!(stone.iter().all(|r| r.output.0 == "default:stone"));
    assert!(stone.iter().any(|r| r.method == "Cooking"), "{stone:?}");

    // what an item is used for
    let used = client.i3().usages("default:stick", timing).await.unwrap();
    assert!(used.len() > 20, "{}", used.len());
    assert!(used.iter().any(|r| r.output.0 == "farming:hoe_stone"));
    // nothing makes the item's own usages up
    assert!(used.iter().all(|r| !r.ingredients.is_empty()));
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3 server"]
async fn live_items_the_page_shows_oddly_are_read_too() {
    let mut client = join("odd").await;
    let timing = ReplyTiming::default();
    // drawn as a 3D model instead of a picture
    let boat = client.i3().recipes("boats:boat", timing).await.unwrap();
    assert!(!boat.is_empty());
    // a name too long for the page's label, which cuts it short
    let long = "stairs:stair_inner_desert_stone_block";
    let stair = client.i3().recipes(long, timing).await.unwrap();
    assert!(stair.iter().all(|r| r.output.0 == long), "{stair:?}");
    assert!(!stair.is_empty());
    // an item the mod does not list
    let e = client.i3().recipes("no_mod:no_item", timing).await;
    assert!(
        matches!(e, Err(ClientError::Mod(ModError::NoItem))),
        "{e:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3 server"]
async fn live_a_recipe_is_crafted_from_the_inventory() {
    let mut client = join("craft").await;
    let timing = ReplyTiming::default();
    for stack in ["default:wood 3", "default:stick 2"] {
        client.send_command("giveme", stack).await.unwrap();
    }
    wait_until(&mut client, |c| {
        carries(c, "default:wood") && carries(c, "default:stick")
    })
    .await;
    client
        .i3()
        .craft("default:pick_wood", 0, 1, timing)
        .await
        .unwrap();
    wait_until(&mut client, |c| carries(c, "default:pick_wood")).await;
    // the ingredients are gone
    assert!(!carries(&client, "default:wood"));
    assert!(!carries(&client, "default:stick"));
    // and without them nothing is made
    let e = client.i3().craft("default:pick_wood", 0, 1, timing).await;
    assert!(e.is_err(), "{e:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the i3 server"]
async fn live_the_recipes_of_many_items_are_collected() {
    let mut client = join("collect").await;
    let timing = ReplyTiming::default();
    let collected = client
        .i3()
        .collect_recipes(|item| !item.starts_with("default:pick_"), timing)
        .await
        .unwrap();
    let names: Vec<_> = collected.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"default:pick_wood"), "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("default:pick_")));
    let wood = collected
        .iter()
        .find(|(n, _)| n == "default:pick_wood")
        .unwrap();
    assert_eq!(wood.1.len(), 1);
    client.disconnect().await.unwrap();
}
