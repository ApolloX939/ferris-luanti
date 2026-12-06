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
use generated_world::*;

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_path_over_rough_ground_is_found_and_walked() {
    let mut client = join("walk").await;
    let (x, z) = place_of(&mut client, Place::HillsAndWater).await;
    let start = land(&mut client, x, z).await;

    // somewhere 12 to 24 nodes off that is not a stroll in a straight line:
    // up or down a hill, or round water
    let mut chosen = None;
    'search: for distance in [16i16, 12, 20, 24] {
        for (dx, dz) in ring(distance) {
            for goal in standing_places(&client, start.x + dx, start.z + dz, start.y, 16) {
                let Ok(path) = client.find_path(goal, &PathOptions::default()) else {
                    continue;
                };
                let straight = f32::from(dx).hypot(f32::from(dz));
                let climb = (goal.y - start.y).abs();
                if climb >= 4 || path.len() as f32 >= 1.4 * straight {
                    chosen = Some((goal, path));
                    break 'search;
                }
            }
        }
    }
    let (goal, path) =
        chosen.unwrap_or_else(|| panic!("no goal up a hill or round water near {start:?}"));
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
