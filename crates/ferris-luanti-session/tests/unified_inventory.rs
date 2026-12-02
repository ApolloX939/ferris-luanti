//! Tests against `unified_inventory`: need the server from `docker/mods-test`.
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test unified_inventory -- --ignored --test-threads=1
//! ```

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::formspec::Submission;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::mods::Ingredient;
use ferris_luanti_session::mods::unified_inventory::all_items_selected;
use ferris_luanti_session::session::{Config, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

async fn join(tag: &str) -> TestClient {
    let server = std::env::var("FERRIS_LUANTI_UNIFIED_INVENTORY_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30012".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 1;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/mods-test running?");
    client.wait_ready().await.unwrap();
    wait_until(&mut client, |c| {
        c.session()
            .inventory_formspec()
            .is_some_and(|f| f.contains("searchbutton"))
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

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_items_are_searched_for_across_pages() {
    let mut client = join("search").await;
    let timing = ReplyTiming::default();
    let picks = client
        .unified_inventory()
        .search_items("pick_", timing)
        .await
        .unwrap();
    assert!(
        picks.contains(&"default:pick_wood".to_string()),
        "{picks:?}"
    );
    assert!(picks.iter().all(|i| i.contains("pick_")), "{picks:?}");
    // everything, which takes several pages
    let all = client
        .unified_inventory()
        .search_items("", timing)
        .await
        .unwrap();
    assert!(all.len() > 200, "{}", all.len());
    assert!(all.contains(&"default:stone".to_string()));
    // and a search that finds nothing
    let none = client
        .unified_inventory()
        .search_items("no_such_item", timing)
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_recipes_and_usages_are_read_from_the_crafting_guide() {
    let mut client = join("recipe").await;
    let timing = ReplyTiming::default();
    let item = |name: &str| Some((Ingredient::Item(name.to_string()), 1));
    let wood = || Some((Ingredient::Group("wood".to_string()), 1));

    let pick = client
        .unified_inventory()
        .recipes("default:pick_wood", timing)
        .await
        .unwrap();
    assert_eq!(pick.len(), 1, "{pick:?}");
    assert_eq!(pick[0].method, "Crafting");
    assert_eq!(pick[0].output, ("default:pick_wood".to_string(), 1));
    assert_eq!(pick[0].width, 3);
    let stick = || item("default:stick");
    assert_eq!(
        pick[0].ingredients,
        [
            wood(),
            wood(),
            wood(),
            None,
            stick(),
            None,
            None,
            stick(),
            None
        ]
    );

    // several ways to one item, and a cooked one
    let planks = client
        .unified_inventory()
        .recipes("default:wood", timing)
        .await
        .unwrap();
    assert!(
        planks
            .iter()
            .any(|r| r.output == ("default:wood".into(), 4)
                && r.ingredients == [item("default:tree")]),
        "{planks:?}"
    );
    let glass = client
        .unified_inventory()
        .recipes("default:glass", timing)
        .await
        .unwrap();
    assert!(
        glass.iter().any(|r| r.method.starts_with("Cooking")),
        "{glass:?}"
    );

    let uses = client
        .unified_inventory()
        .usages("default:stick", timing)
        .await
        .unwrap();
    assert!(
        uses.iter().any(|r| r.output.0 == "default:pick_wood"),
        "{uses:?}"
    );
    // and back to recipes after looking at usages
    let sticks = client
        .unified_inventory()
        .recipes("default:stick", timing)
        .await
        .unwrap();
    assert!(
        sticks.iter().all(|r| r.output.0 == "default:stick"),
        "{sticks:?}"
    );

    let dirt = client
        .unified_inventory()
        .recipes("default:diamond_in_the_rough", timing)
        .await
        .unwrap();
    assert!(dirt.is_empty(), "{dirt:?}");
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_the_guide_fills_the_craft_grid() {
    let mut client = join("grid").await;
    client.send_command("giveme", "default:tree").await.unwrap();
    wait_until(&mut client, |c| {
        c.session()
            .inventory()
            .item("main", 0)
            .is_some_and(|i| i.name == "default:tree")
    })
    .await;
    let timing = ReplyTiming::default();
    // planks have several recipes: pick the one from a tree
    let recipes = client
        .unified_inventory()
        .recipes("default:wood", timing)
        .await
        .unwrap();
    let tree = Some((Ingredient::Item("default:tree".into()), 1));
    let from_tree = recipes
        .iter()
        .position(|r| r.ingredients == [tree.clone()])
        .expect("a recipe from a tree");
    client
        .unified_inventory()
        .fill_craft_grid("default:wood", from_tree, timing)
        .await
        .unwrap();
    wait_until(&mut client, |c| {
        c.session()
            .inventory()
            .item("craftpreview", 0)
            .is_some_and(|i| i.name == "default:wood" && i.count == 4)
    })
    .await;
    client.disconnect().await.unwrap();
}

/// The craft grid as (name, count) per slot, empty slots as ("", 0).
fn grid(client: &TestClient) -> Vec<(String, u16)> {
    client
        .session()
        .inventory()
        .list("craft")
        .map(|list| {
            list.items
                .iter()
                .map(|i| {
                    if i.is_empty() {
                        (String::new(), 0)
                    } else {
                        (i.name.clone(), i.count)
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn counts(client: &TestClient) -> Vec<u16> {
    grid(client).iter().map(|(_, count)| *count).collect()
}

/// Gives `stack` and puts it in the first slot of the craft grid.
async fn into_grid(client: &mut TestClient, stack: &str, count: u16) {
    client.send_command("giveme", stack).await.unwrap();
    wait_until(client, |c| {
        c.session()
            .inventory()
            .item("main", 0)
            .is_some_and(|i| i.count == count)
    })
    .await;
    client.move_items(0, "main", 0, "craft", 0).await.unwrap();
    wait_until(client, |c| counts(c).first() == Some(&count)).await;
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_the_plus_buttons_organize_rotate_and_clear_the_grid() {
    let mut client = join("plus").await;
    let timing = ReplyTiming::default();
    into_grid(&mut client, "default:cobble 4", 4).await;

    // the fourth pattern is the top row
    client
        .unified_inventory()
        .organize_craft_grid(4, timing)
        .await
        .unwrap();
    wait_until(&mut client, |c| counts(c)[..4] == [2, 1, 1, 0]).await;

    // a turn clockwise moves the top row to the right column
    client
        .unified_inventory()
        .rotate_craft_grid(timing)
        .await
        .unwrap();
    wait_until(&mut client, |c| counts(c) == [0, 0, 2, 0, 0, 1, 0, 0, 1]).await;

    client
        .unified_inventory()
        .clear_craft_grid(timing)
        .await
        .unwrap();
    wait_until(&mut client, |c| {
        counts(c).iter().all(|&n| n == 0)
            && c.session()
                .inventory()
                .item("main", 0)
                .is_some_and(|i| i.count == 4)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_craft_all_uses_up_the_grid() {
    let mut client = join("all").await;
    into_grid(&mut client, "default:tree 3", 3).await;
    wait_until(&mut client, |c| {
        c.session()
            .inventory()
            .item("craftpreview", 0)
            .is_some_and(|i| i.name == "default:wood")
    })
    .await;
    client
        .unified_inventory()
        .craft_all(ReplyTiming::default())
        .await
        .unwrap();
    wait_until(&mut client, |c| {
        let planks = c.session().inventory().list("main").map_or(0, |list| {
            list.items
                .iter()
                .filter(|i| i.name == "default:wood")
                .map(|i| u32::from(i.count))
                .sum()
        });
        planks == 12 && counts(c).iter().all(|&n| n == 0)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_every_item_is_searched_whatever_category_was_left_open() {
    let mut client = join("category").await;
    let timing = ReplyTiming::default();
    // someone left the browser on a category
    let tools = Submission {
        fields: [("category_tools".to_string(), String::new())].into(),
    };
    client.send_form_fields("", &tools).await.unwrap();
    wait_until(&mut client, |c| {
        c.session()
            .inventory_formspec()
            .is_some_and(|f| all_items_selected(f) == Some(false))
    })
    .await;

    let all = client
        .unified_inventory()
        .search_items("", timing)
        .await
        .unwrap();
    assert!(all.contains(&"default:stone".to_string()), "{}", all.len());
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server"]
async fn live_the_recipes_of_every_item_are_collected() {
    let mut client = join("collect").await;
    let started = std::time::Instant::now();
    let collected = client
        .unified_inventory()
        .collect_recipes(|_| false, ReplyTiming::default())
        .await
        .unwrap();
    let with = collected.iter().filter(|(_, r)| !r.is_empty()).count();
    println!(
        "{} items, {with} with recipes, in {:?}",
        collected.len(),
        started.elapsed()
    );

    let find = |name: &str| collected.iter().find(|(item, _)| item == name);
    assert!(!find("default:pick_wood").unwrap().1.is_empty());
    // stairs are hidden while the search box is empty
    assert!(!find("stairs:stair_wood").unwrap().1.is_empty());
    // items without a recipe are there too, to tell them from unknown ones
    assert!(collected.iter().any(|(_, recipes)| recipes.is_empty()));
    // each item once, and every ingredient that is a plain item among them
    let names: std::collections::BTreeSet<_> = collected.iter().map(|(i, _)| i).collect();
    assert_eq!(names.len(), collected.len());
    for (item, recipes) in &collected {
        for (ingredient, _) in recipes.iter().flat_map(|r| r.ingredients.iter().flatten()) {
            if let Ingredient::Item(name) = ingredient {
                assert!(names.contains(name), "{name}, in {item}, was not collected");
            }
        }
    }

    // what is known already can be left out
    let rest = client
        .unified_inventory()
        .collect_recipes(|item| item != "default:stick", ReplyTiming::default())
        .await
        .unwrap();
    assert_eq!(rest.len(), 1);
    client.disconnect().await.unwrap();
}
