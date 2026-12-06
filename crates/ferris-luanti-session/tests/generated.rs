//! Integration tests against the generated-world test server: Minetest Game
//! on Luanti's default map generator (v7), under survival rules.
//!
//! These are opt-in (`#[ignore]`) and need the `generated` server from
//! `docker/luanti-test` to be running:
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test generated -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_GENERATED_SERVER` to override the address (default
//! `127.0.0.1:30017`). Only ever point this at a throwaway server.
//!
//! The helpers are in `common/generated_world.rs`.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "common/generated_world.rs"]
mod generated_world;

use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::path::PathOptions;
use ferris_luanti_session::physics::WalkInput;
use generated_world::*;

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_path_over_rough_ground_is_found_and_walked() {
    let mut client = join("walk").await;
    let (x, z) = place_of(&mut client, Place::HillsAndWater).await;
    let start = land(&mut client, x, z).await;

    let (goal, path) = climb_from(&mut client, start)
        .unwrap_or_else(|| panic!("no goal up a hill or round water near {start:?}"));
    println!("from {start:?} to {goal:?}: {} places", path.len());

    let (arrived, moved_back) = follow(&mut client, path, Duration::from_secs(60)).await;
    let p = client.session().player().position().unwrap();
    assert!(arrived, "never reached {goal:?}: at {p:?}");
    assert_eq!(moved_back, 0, "the server moved the player back");
    assert_eq!((cell_of(p).x, cell_of(p).z), (goal.x, goal.z));
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_each_known_place_is_found_and_has_what_it_should() {
    let mut client = join("places").await;
    for place in Place::ALL {
        let (x, z) = place_of(&mut client, place).await;
        assert!(
            visit(&mut client, x, z).await,
            "no map of {place:?} at {x} {z}"
        );
        assert!(
            place.fits(&look_around(&client, x, z)),
            "{place:?} at {x} {z}"
        );
    }
    client.disconnect().await.unwrap();
}

/// The search the tests fall back on when the world changed. It is slow (a
/// few minutes), so run it on its own after changing [`Place::fits`] or the
/// search: `cargo test ... --test generated live_a_search -- --ignored`.
#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_search_from_spawn_finds_every_kind_of_place() {
    let mut client = join("search").await;
    let found = search(&mut client).await;
    println!("found {found:?}");
    for place in Place::ALL {
        let &(x, z) = found
            .get(place.key())
            .unwrap_or_else(|| panic!("no {place:?} found; found {found:?}"));
        assert!(
            visit(&mut client, x, z).await,
            "no map of {place:?} at {x} {z}"
        );
        assert!(
            place.fits(&look_around(&client, x, z)),
            "{place:?} at {x} {z}"
        );
    }
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_water_drowns_and_a_path_goes_round_it() {
    let mut client = join("water").await;
    let (x, z) = place_of(&mut client, Place::Water).await;
    let start = land(&mut client, x, z).await;

    // the sea drowns, and its shore does not
    let water = water_near(&client, start).expect("water near the shore");
    let hazard = client.session().hazard_at(water).unwrap();
    assert!(hazard.drowning > 0, "{hazard:?}");
    assert!(!client.session().hazard_at(start).unwrap().is_dangerous());

    // a place across water: the straight way is wet for a few nodes, the
    // path is not
    let mut chosen = None;
    'search: for distance in [12i16, 16, 20, 24] {
        for (dx, dz) in ring(distance) {
            if wet_columns(&client, start, dx, dz) < 3 {
                continue;
            }
            for goal in standing_places(&client, start.x + dx, start.z + dz, start.y, 4) {
                let Ok(path) = client.find_path(goal, &PathOptions::default()) else {
                    continue;
                };
                chosen = Some((goal, path));
                break 'search;
            }
        }
    }
    let (goal, path) = chosen.unwrap_or_else(|| panic!("no dry way round water near {start:?}"));
    println!(
        "from {start:?} round water to {goal:?}: {} places",
        path.len()
    );
    let wet: Vec<_> = path
        .iter()
        .filter(|&&p| node_at(&client, p).is_some_and(|n| n.contains("water")))
        .collect();
    assert!(wet.is_empty(), "the path goes through water at {wet:?}");

    let (arrived, moved_back) = follow(&mut client, path, Duration::from_secs(60)).await;
    let p = client.session().player().position().unwrap();
    assert!(arrived, "never reached {goal:?}: at {p:?}");
    assert_eq!(moved_back, 0, "the server moved the player back");
    assert!(
        client.session().player().hp() == Some(20),
        "hurt on the way"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_lava_in_a_cave_is_reported_kept_out_of_and_really_hurts() {
    let mut client = join("lava").await;
    // lava is only in large caves (from y -33 down, half of them flooded,
    // with water or lava); the nearest to spawn is near y -300
    let (lava, stand) = find_node(&mut client, "default:lava_source", 96, -400).await;
    println!("lava at {lava:?}, standing at {stand:?}");
    client
        .send_command("teleport", &format!("{},{},{}", stand.x, stand.y, stand.z))
        .await
        .unwrap();
    wait_until(&mut client, "the cave", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| cell_of(p) == stand)
            && node_at(c, lava).as_deref() == Some("default:lava_source")
    })
    .await;
    client.set_look(20.0, 0.0);
    settle(&mut client, Duration::from_secs(2)).await;

    // lava burns 8 a second and drowns (docs/games/minetest_game.md)
    let hazard = client.session().hazard_at(lava).unwrap();
    assert_eq!(hazard.damage_per_second, 8, "{hazard:?}");
    assert!(hazard.drowning > 0, "{hazard:?}");
    assert!(!client.session().hazard_at(stand).unwrap().is_dangerous());

    // no path in the cave puts any part of the body in lava
    let hot = |c: &TestClient, p: V3s16| {
        [p, V3s16 { y: p.y + 1, ..p }].into_iter().any(|q| {
            c.session()
                .hazard_at(q)
                .is_some_and(|h| h.damage_per_second > 0)
        })
    };
    let mut paths = 0;
    for dz in -6..=6 {
        for dx in -6..=6 {
            for goal in standing_places(&client, stand.x + dx, stand.z + dz, stand.y, 3) {
                if let Ok(path) = client.find_path(goal, &PathOptions::default()) {
                    paths += 1;
                    assert!(
                        !path.iter().any(|&p| hot(&client, p)),
                        "{path:?} goes through lava"
                    );
                }
            }
        }
    }
    println!("{paths} paths in the cave, none through lava");
    assert!(paths > 0, "nowhere to walk to in the cave");
    let straight = client.find_path(lava, &PathOptions::default().with_avoid_hazards(false));
    let safe = client.find_path(lava, &PathOptions::default());
    assert!(
        safe.is_err(),
        "a safe path into lava: {safe:?} (unsafe: {straight:?})"
    );

    // and stepping in hurts
    client
        .send_command("teleport", &format!("{},{},{}", lava.x, lava.y, lava.z))
        .await
        .unwrap();
    wait_until(&mut client, "the burn", |c| {
        c.session().player().hp().is_some_and(|hp| hp < 20)
    })
    .await;
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_trunk_dirt_and_coal_are_dug_with_their_tools_and_collected() {
    let mut client = join("dig").await;
    let (x, z) = place_of(&mut client, Place::Forest).await;
    let feet = land(&mut client, x, z).await;

    // a trunk at the height of the body, chopped with an axe
    let trunk = nearest(&client, feet, 12, 0..=1, |n| n.ends_with("tree"))
        .unwrap_or_else(|| panic!("no trunk near {feet:?}"));
    let wood = node_at(&client, trunk).unwrap();
    wield(&mut client, "default:axe_stone").await;
    go_beside(&mut client, trunk).await;
    dig_and_collect(&mut client, trunk, &wood).await;

    // the forest floor, with a shovel: dirt, with grass or litter on it or
    // not, gives dirt (earlier runs on this server may have dug the nearest)
    let here = cell_of(client.session().player().position().unwrap());
    let floor = nearest(&client, here, 6, -2..=0, |n| n.starts_with("default:dirt"))
        .unwrap_or_else(|| panic!("no dirt near {here:?}"));
    wield(&mut client, "default:shovel_stone").await;
    go_beside(&mut client, floor).await;
    dig_and_collect(&mut client, floor, "default:dirt").await;

    // coal in a cave, with a pick
    let (coal, stand) = find_node(&mut client, "default:stone_with_coal", 48, -64).await;
    client
        .send_command("teleport", &format!("{},{},{}", stand.x, stand.y, stand.z))
        .await
        .unwrap();
    wait_until(&mut client, "the coal", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| cell_of(p) == stand)
            && node_at(c, coal).as_deref() == Some("default:stone_with_coal")
    })
    .await;
    wield(&mut client, "default:pick_stone").await;
    go_beside(&mut client, coal).await;
    dig_and_collect(&mut client, coal, "default:coal_lump").await;
    client.disconnect().await.unwrap();
}

/// Puts a new bot in the rock `height` nodes above `target`, looking down,
/// and says whether its map has `target` a few seconds later.
async fn known_from_above(target: V3s16, height: i16) -> bool {
    let mut bot = join("rock").await;
    teleport_to(
        &mut bot,
        V3s16 {
            y: target.y + height,
            ..target
        },
    )
    .await;
    bot.set_look(90.0, 0.0);
    settle(&mut bot, Duration::from_secs(3)).await;
    let known = node_at(&bot, target).is_some();
    bot.disconnect().await.unwrap();
    known
}

/// The server sends a player the blocks around it even where solid ground
/// hides them (only farther ones it holds back): in rock, a bot knows what
/// is below it some way down.
async fn buried_is_known_from_above(node: &str) {
    let mut scout = join("scout").await;
    let (target, _) = find_buried(&mut scout, node, 64, false).await;
    scout.disconnect().await.unwrap();
    println!("{node} at {target:?}, under 64 nodes of rock or more");
    for height in [8, 32] {
        assert!(
            known_from_above(target, height).await,
            "{node} not known from {height} above"
        );
    }
    assert!(
        !known_from_above(target, 64).await,
        "{node} known from 64 above"
    );
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_lava_under_rock_is_known_from_32_nodes_above_but_not_64() {
    buried_is_known_from_above("default:lava_source").await;
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_cave_under_rock_is_known_from_32_nodes_above_but_not_64() {
    buried_is_known_from_above("air").await;
}

/// A bot digs straight down from 60 nodes above a buried `node`, with a
/// steel pick, until its map has the node, and says how high above it its
/// feet were then.
async fn mine_down_until_known(node: &str) -> i16 {
    // a scout finds the place, so the miner has seen nothing of it
    let mut scout = join("scout").await;
    let (target, top) = find_buried(&mut scout, node, 60, true).await;
    scout.disconnect().await.unwrap();
    let mut bot = join("miner").await;
    teleport_to(&mut bot, top).await;
    bot.set_look(90.0, 0.0);
    wield(&mut bot, "default:pick_steel").await;
    loop {
        let feet = cell_of(bot.session().player().position().unwrap());
        let above = feet.y - target.y;
        if node_at(&bot, target).is_some() {
            bot.disconnect().await.unwrap();
            return above;
        }
        assert!(
            above > 2,
            "{node} still not known with the feet {above} above it"
        );
        let below = V3s16 {
            y: feet.y - 1,
            ..feet
        };
        dig_out(&mut bot, below).await;
        // drop into the hole
        for _ in 0..12 {
            bot.walk(WalkInput::default(), 0.09).unwrap();
            settle(&mut bot, Duration::from_millis(90)).await;
        }
    }
}

/// Digs `pos` until it is air. The server drops a dig without a word now and
/// then (seen right after a long server step), so a dig that has not taken
/// some time after it should have is tried again.
async fn dig_out(bot: &mut TestClient, pos: V3s16) {
    for _ in 0..3 {
        let params = bot.dig(pos).await.unwrap();
        let wait = Duration::from_secs_f32(params.time) + Duration::from_secs(3);
        let gone = tokio::time::timeout(wait, async {
            while node_at(bot, pos).as_deref() != Some("air") {
                bot.next_event()
                    .await
                    .expect("client error")
                    .expect("the connection closed");
            }
        })
        .await;
        if gone.is_ok() {
            return;
        }
    }
    panic!("{pos:?} is still {:?} after three digs", node_at(bot, pos));
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_miner_digging_down_knows_of_lava_30_nodes_before_it() {
    let above = mine_down_until_known("default:lava_source").await;
    println!("lava known with the feet {above} above it");
    assert!(above >= 30, "known only {above} above");
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_miner_digging_down_knows_of_a_cave_30_nodes_before_it() {
    let above = mine_down_until_known("air").await;
    println!("the cave known with the feet {above} above it");
    assert!(above >= 30, "known only {above} above");
}

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_ore_inside_rock_is_known() {
    let mut scout = join("scout").await;
    let (ore, _) = find_buried(&mut scout, "default:stone_with_iron", 16, false).await;
    scout.disconnect().await.unwrap();
    let mut bot = join("ore").await;
    let feet = V3s16 {
        y: ore.y + 12,
        ..ore
    };
    teleport_to(&mut bot, feet).await;
    bot.set_look(90.0, 0.0);
    settle(&mut bot, Duration::from_secs(3)).await;
    assert_eq!(
        node_at(&bot, ore).as_deref(),
        Some("default:stone_with_iron")
    );
    // and it is behind rock: the column from the ore up to the player is solid
    for y in ore.y + 1..feet.y {
        let pos = V3s16 { y, ..ore };
        assert!(
            walkable(&bot, pos),
            "{:?} at {pos:?} is not rock",
            node_at(&bot, pos)
        );
    }
    bot.disconnect().await.unwrap();
}
