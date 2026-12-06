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
//! The world has a fixed seed, but the tests look for what they need (ground
//! to walk to, water, a tree) rather than relying on where it is.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_session::client::Client;
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::path::{Follow, PathFollower, PathOptions};
use ferris_luanti_session::physics::WalkInput;
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::{Instant, timeout};

type TestClient = Client<SrpLogin>;

fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_GENERATED_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30017".to_string())
}

/// Joins under a name no earlier run used, and waits to be placed.
async fn join(tag: &str) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    // enough to see from above the hills down to the sea (see `visit`)
    config.view_range = 7;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the generated-world server; is docker/luanti-test running?");
    client.wait_ready().await.expect("join");
    wait_until(&mut client, "a position and health", |c| {
        c.session().player().position().is_some() && c.session().player().hp().is_some()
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

/// Reads events for `how_long`, so the map around the player can arrive.
async fn settle(client: &mut TestClient, how_long: Duration) {
    let _ = timeout(how_long, async {
        while client.next_event().await.expect("client error").is_some() {}
    })
    .await;
}

fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

fn cell_of(p: V3f) -> V3s16 {
    V3s16 {
        x: p.x.round() as i16,
        y: (p.y + 0.5).floor() as i16,
        z: p.z.round() as i16,
    }
}

/// Places to stand on in the column at `x`, `z`, at most `reach` from height
/// `y`, highest first: air for the feet and the head above something that is
/// not air or a liquid.
fn standing_places(client: &TestClient, x: i16, z: i16, y: i16, reach: i16) -> Vec<V3s16> {
    let free = |pos| node_at(client, pos).as_deref() == Some("air");
    (y - reach..=y + reach)
        .rev()
        .map(|y| V3s16 { x, y, z })
        .filter(|&feet| {
            let below = V3s16 {
                y: feet.y - 1,
                ..feet
            };
            let head = V3s16 {
                y: feet.y + 1,
                ..feet
            };
            free(feet)
                && free(head)
                && node_at(client, below)
                    .is_some_and(|n| n != "air" && !n.contains("water") && !n.contains("lava"))
        })
        .collect()
}

/// The columns `distance` nodes from a center (on a square's edge), every
/// fourth one.
fn ring(distance: i16) -> Vec<(i16, i16)> {
    (-distance..distance)
        .step_by(4)
        .flat_map(|t| {
            [
                (t, -distance),
                (distance, t),
                (-t, distance),
                (-distance, -t),
            ]
        })
        .collect()
}

/// Puts the player on dry, open ground near `x`, `z`, which [`visit`] has
/// just seen, and waits until it stands there. Returns where its feet are.
async fn land(client: &mut TestClient, x: i16, z: i16) -> V3s16 {
    let feet = (0..=LOOK_RADIUS)
        .flat_map(|d| if d == 0 { vec![(0, 0)] } else { ring(d) })
        .find_map(|(dx, dz)| {
            // the highest place in the column, so not in a cave
            let top = *standing_places(client, x + dx, z + dz, VISIT_HEIGHT / 2, 60).first()?;
            let below = node_at(
                client,
                V3s16 {
                    y: top.y - 1,
                    ..top
                },
            )?;
            (!below.contains("leaves") && !below.contains("tree")).then_some(top)
        })
        .unwrap_or_else(|| panic!("no dry ground near {x} {z}"));
    client
        .send_command("teleport", &format!("{},{},{}", feet.x, feet.y, feet.z))
        .await
        .unwrap();
    wait_until(client, "the landing", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| cell_of(p) == feet)
    })
    .await;
    // face ahead and a little down, so the server sends the map around
    client.set_look(20.0, 0.0);
    // stand on the ground for a moment, as the server wants positions
    for _ in 0..10 {
        client.walk(WalkInput::default(), 0.09).expect("walk");
        settle(client, Duration::from_millis(90)).await;
    }
    feet
}

/// The water source nearest `from` at the height of its feet or a little
/// below, within [`LOOK_RADIUS`].
fn water_near(client: &TestClient, from: V3s16) -> Option<V3s16> {
    (1..=LOOK_RADIUS)
        .flat_map(|d| ring(d).into_iter().chain((-d..d).map(move |t| (t, d))))
        .flat_map(|(dx, dz)| {
            (-3..=0).map(move |dy| V3s16 {
                x: from.x + dx,
                y: from.y + dy,
                z: from.z + dz,
            })
        })
        .find(|&pos| node_at(client, pos).as_deref() == Some("default:water_source"))
}

/// How many columns on the straight line from `from` to `dx`, `dz` away from
/// it have water on top.
fn wet_columns(client: &TestClient, from: V3s16, dx: i16, dz: i16) -> usize {
    let steps = dx.abs().max(dz.abs());
    (1..steps)
        .filter(|i| {
            let x = from.x + dx * i / steps;
            let z = from.z + dz * i / steps;
            (from.y - 4..=from.y + 4)
                .rev()
                .find_map(|y| {
                    let name = node_at(client, V3s16 { x, y, z })?;
                    (name != "air").then_some(name)
                })
                .is_some_and(|n| n.contains("water"))
        })
        .count()
}

/// Walks the player along `path` with the library's physics, every 0.09 s as
/// the server wants positions. Returns whether it got there and how many
/// times the server moved the player back on the way.
async fn follow(client: &mut TestClient, path: Vec<V3s16>, max: Duration) -> (bool, usize) {
    let mut follower = PathFollower::new(path);
    let mut moved_back = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    let end = Instant::now() + max;
    loop {
        if Instant::now() > end {
            return (false, moved_back);
        }
        tokio::select! {
            _ = tick.tick() => {
                let p = client.session().player().position().expect("a position");
                match follower.next_input(p, 0.09) {
                    Follow::Walk(input) => client.walk(input, 0.09).expect("walk"),
                    Follow::Arrived => return (true, moved_back),
                    _ => return (false, moved_back),
                }
            }
            event = client.next_event() => {
                if let Some(Event::Moved { .. }) = event.expect("client error") {
                    moved_back += 1;
                }
            }
        }
    }
}

/// The world the places in [`Place::surveyed`] were found in, as `/ft_world`
/// reports it: the map generator and the seed (`fixed_map_seed = ferris`).
const SURVEYED_WORLD: &str = "v7 1556048334370418324";

/// Where places found by a search are kept between runs. Delete it to search
/// again.
const FOUND_PLACES: &str = concat!(env!("CARGO_TARGET_TMPDIR"), "/generated-world-places.txt");

/// A kind of place a test needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Hills that rise well above water.
    HillsAndWater,
    /// Water beside flat ground.
    Water,
    /// A forest.
    Forest,
}

impl Place {
    const ALL: [Self; 3] = [Self::HillsAndWater, Self::Water, Self::Forest];

    fn key(self) -> &'static str {
        match self {
            Self::HillsAndWater => "hills_and_water",
            Self::Water => "water",
            Self::Forest => "forest",
        }
    }

    /// Where a survey of [`SURVEYED_WORLD`] found it, as `x`, `z`.
    fn surveyed(self) -> (i16, i16) {
        match self {
            Self::HillsAndWater => (-192, 160),
            Self::Water => (-128, 128),
            Self::Forest => (-144, 256),
        }
    }

    /// Whether what is around a place makes it one of these.
    fn fits(self, around: &Surroundings) -> bool {
        match self {
            Self::HillsAndWater => around.water >= 50 && around.highest_ground >= 40,
            Self::Water => {
                around.water >= 200 && around.ground >= 30 && around.highest_ground <= 10
            }
            Self::Forest => around.trees >= 150,
        }
    }
}

/// What the top of each column around a place is, every second column up to
/// [`LOOK_RADIUS`] nodes away.
#[derive(Debug, Default)]
struct Surroundings {
    water: usize,
    trees: usize,
    ground: usize,
    highest_ground: i16,
}

const LOOK_RADIUS: i16 = 24;

/// The heights searched for the top of a column: from sea level (1) down a
/// little and up to the highest hills.
const LOOK_HEIGHTS: std::ops::RangeInclusive<i16> = -20..=100;

fn look_around(client: &TestClient, x: i16, z: i16) -> Surroundings {
    let mut around = Surroundings {
        highest_ground: i16::MIN,
        ..Surroundings::default()
    };
    for dz in (-LOOK_RADIUS..=LOOK_RADIUS).step_by(2) {
        for dx in (-LOOK_RADIUS..=LOOK_RADIUS).step_by(2) {
            let top = LOOK_HEIGHTS.rev().find_map(|y| {
                let name = node_at(
                    client,
                    V3s16 {
                        x: x + dx,
                        y,
                        z: z + dz,
                    },
                )?;
                (name != "air" && name != "ignore").then_some((y, name))
            });
            match top {
                Some((_, name)) if name.contains("water") => around.water += 1,
                Some((_, name)) if name.contains("tree") || name.contains("leaves") => {
                    around.trees += 1
                }
                Some((y, _)) => {
                    around.ground += 1;
                    around.highest_ground = around.highest_ground.max(y);
                }
                None => {}
            }
        }
    }
    around
}

/// Teleports above the hills at `x`, `z`, looks straight down, and waits
/// until the map below stops arriving. The server sends only what is in the
/// player's sight past the nearest few blocks, and nothing hidden behind
/// solid ground, so it has to be seen from the open air. The player is left
/// there, floating: do not walk until landed.
async fn visit(client: &mut TestClient, x: i16, z: i16) {
    client
        .send_command("teleport", &format!("{x},{VISIT_HEIGHT},{z}"))
        .await
        .unwrap();
    wait_until(client, "the teleport", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| (p.x - f32::from(x)).abs() < 1.0 && (p.z - f32::from(z)).abs() < 1.0)
    })
    .await;
    // the teleport sets which way the player looks too
    client.set_look(90.0, 0.0);
    let mut last = client.session().world().block_count();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        settle(client, Duration::from_millis(700)).await;
        let count = client.session().world().block_count();
        if count == last {
            break;
        }
        last = count;
    }
}

/// Above the highest hills near spawn (100), and within
/// [`Config::view_range`] of sea level.
const VISIT_HEIGHT: i16 = 104;

/// Where to find `place`: the known one if the world is still the one it was
/// found in and it still looks right, else one found by searching outward
/// from spawn, which is kept in [`FOUND_PLACES`] for later runs.
async fn place_of(client: &mut TestClient, place: Place) -> (i16, i16) {
    let reply = client
        .run_command("ft_world", "", ReplyTiming::default())
        .await
        .unwrap();
    let world = reply
        .lines
        .iter()
        .find_map(|l| l.strip_prefix("ferris_test: world "))
        .expect("the test mod's answer to /ft_world")
        .to_string();
    let mut candidates = Vec::new();
    if let Some(found) = read_found_places(&world) {
        candidates.extend(found.get(place.key()).copied());
    }
    if world == SURVEYED_WORLD {
        candidates.push(place.surveyed());
    }
    for (x, z) in candidates {
        visit(client, x, z).await;
        if place.fits(&look_around(client, x, z)) {
            return (x, z);
        }
    }
    println!("{place:?} is not where it was ({world}): searching");
    let found = search(client).await;
    write_found_places(&world, &found);
    *found
        .get(place.key())
        .unwrap_or_else(|| panic!("no {place:?} found near spawn; found {found:?}"))
}

/// Visits places ever farther from spawn until every kind of [`Place`] is
/// found, or none is within [`SEARCH_RADIUS`].
async fn search(client: &mut TestClient) -> std::collections::BTreeMap<String, (i16, i16)> {
    let mut found = std::collections::BTreeMap::new();
    let mut spots: Vec<(i16, i16)> = (-SEARCH_RADIUS..=SEARCH_RADIUS)
        .step_by(SEARCH_STEP)
        .flat_map(|z| {
            (-SEARCH_RADIUS..=SEARCH_RADIUS)
                .step_by(SEARCH_STEP)
                .map(move |x| (x, z))
        })
        .collect();
    spots.sort_by_key(|&(x, z)| i32::from(x).pow(2) + i32::from(z).pow(2));
    for (x, z) in spots {
        visit(client, x, z).await;
        let around = look_around(client, x, z);
        for place in Place::ALL {
            if place.fits(&around) {
                found.entry(place.key().to_string()).or_insert((x, z));
            }
        }
        if found.len() == Place::ALL.len() {
            break;
        }
    }
    found
}

const SEARCH_RADIUS: i16 = 512;
const SEARCH_STEP: usize = 64;

/// The places in [`FOUND_PLACES`], if it was written for `world`. Its first
/// line is `world` and the map generator and seed; each other line a
/// [`Place::key`] and the place's `x` and `z`.
fn read_found_places(world: &str) -> Option<std::collections::BTreeMap<String, (i16, i16)>> {
    let text = std::fs::read_to_string(FOUND_PLACES).ok()?;
    let mut lines = text.lines();
    if lines.next()?.strip_prefix("world ")? != world {
        return None;
    }
    Some(
        lines
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let key = words.next()?.to_string();
                let x = words.next()?.parse().ok()?;
                let z = words.next()?.parse().ok()?;
                Some((key, (x, z)))
            })
            .collect(),
    )
}

fn write_found_places(world: &str, found: &std::collections::BTreeMap<String, (i16, i16)>) {
    let mut text = format!("world {world}\n");
    for (key, (x, z)) in found {
        text += &format!("{key} {x} {z}\n");
    }
    std::fs::write(FOUND_PLACES, text).expect("could not keep the places found");
}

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
        visit(&mut client, x, z).await;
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
        visit(&mut client, x, z).await;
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
