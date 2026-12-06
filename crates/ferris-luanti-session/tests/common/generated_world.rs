//! Helpers for tests against the generated-world test server (Minetest Game
//! on Luanti's default map generator, under survival rules): joining, and
//! finding, seeing and getting to the places the tests need. Shared by the
//! session crate's `tests/generated.rs` and the storage crate's, which
//! includes this file by its path.
//!
//! The world has a fixed seed, but the tests look for what they need (ground
//! to walk to, water, a tree) rather than relying on where it is.

// not every test uses every helper
#![allow(dead_code)]
use std::time::Duration;

use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_session::client::Client;
use ferris_luanti_session::command::ReplyTiming;
use ferris_luanti_session::path::{Follow, PathFollower, PathOptions};
use ferris_luanti_session::physics::WalkInput;
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::{Instant, timeout};

pub(crate) type TestClient = Client<SrpLogin>;

pub(crate) fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_GENERATED_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30017".to_string())
}

/// Joins under a name no earlier run used, and waits to be placed.
pub(crate) async fn join(tag: &str) -> TestClient {
    // enough to see from above the hills down to the sea (see `visit`)
    join_with_view_range(tag, 7).await
}

/// [`join`], asking the server for blocks only `blocks` around the player.
pub(crate) async fn join_with_view_range(tag: &str, blocks: u8) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = blocks;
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
pub(crate) async fn wait_until(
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
pub(crate) async fn settle(client: &mut TestClient, how_long: Duration) {
    let _ = timeout(how_long, async {
        while client.next_event().await.expect("client error").is_some() {}
    })
    .await;
}

pub(crate) fn node_at(client: &TestClient, pos: V3s16) -> Option<String> {
    let node = client.session().world().node(pos)?;
    client.session().node_name(node.content).map(str::to_string)
}

pub(crate) fn cell_of(p: V3f) -> V3s16 {
    V3s16 {
        x: p.x.round() as i16,
        y: (p.y + 0.5).floor() as i16,
        z: p.z.round() as i16,
    }
}

/// Places to stand on in the column at `x`, `z`, at most `reach` from height
/// `y`, highest first: air for the feet and the head above something a
/// player cannot fall through (not a plant, say, or a liquid).
pub(crate) fn standing_places(
    client: &TestClient,
    x: i16,
    z: i16,
    y: i16,
    reach: i16,
) -> Vec<V3s16> {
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
            free(feet) && free(head) && walkable(client, below)
        })
        .collect()
}

/// Whether the node at `pos` holds a player up, by its definition.
pub(crate) fn walkable(client: &TestClient, pos: V3s16) -> bool {
    let Some(node) = client.session().world().node(pos) else {
        return false;
    };
    client
        .session()
        .node_defs()
        .and_then(|defs| defs.get(node.content).ok().flatten())
        .is_some_and(|def| def.walkable)
}

/// The columns `distance` nodes from a center (on a square's edge), every
/// fourth one.
pub(crate) fn ring(distance: i16) -> Vec<(i16, i16)> {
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
pub(crate) async fn land(client: &mut TestClient, x: i16, z: i16) -> V3s16 {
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

/// Somewhere 12 to 24 nodes from `start` that is not a stroll in a straight
/// line: at least 4 nodes up or down a hill, or a way at least 1.4 times as
/// long as the straight line (round water, say), and the way there.
pub(crate) fn climb_from(client: &mut TestClient, start: V3s16) -> Option<(V3s16, Vec<V3s16>)> {
    for distance in [16i16, 12, 20, 24] {
        for (dx, dz) in ring(distance) {
            for goal in standing_places(client, start.x + dx, start.z + dz, start.y, 16) {
                let Ok(path) = client.find_path(goal, &PathOptions::default()) else {
                    continue;
                };
                let straight = f32::from(dx).hypot(f32::from(dz));
                let climb = (goal.y - start.y).abs();
                if climb >= 4 || path.len() as f32 >= 1.4 * straight {
                    return Some((goal, path));
                }
            }
        }
    }
    None
}

/// The water source nearest `from` at the height of its feet or a little
/// below, within [`LOOK_RADIUS`].
pub(crate) fn water_near(client: &TestClient, from: V3s16) -> Option<V3s16> {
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
pub(crate) fn wet_columns(client: &TestClient, from: V3s16, dx: i16, dz: i16) -> usize {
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

/// The nearest node to `from` that `wanted` picks, at most `radius` away
/// sideways and at a height in `heights` above it.
pub(crate) fn nearest(
    client: &TestClient,
    from: V3s16,
    radius: i16,
    heights: std::ops::RangeInclusive<i16>,
    wanted: impl Fn(&str) -> bool,
) -> Option<V3s16> {
    let mut found: Vec<V3s16> = (-radius..=radius)
        .flat_map(|dz| (-radius..=radius).map(move |dx| (dx, dz)))
        .flat_map(|(dx, dz)| {
            heights.clone().map(move |dy| V3s16 {
                x: from.x + dx,
                y: from.y + dy,
                z: from.z + dz,
            })
        })
        .filter(|&p| node_at(client, p).is_some_and(|n| wanted(&n)))
        .collect();
    let distance = |p: &V3s16| {
        i32::from(p.x - from.x).pow(2)
            + i32::from(p.y - from.y).pow(2)
            + i32::from(p.z - from.z).pow(2)
    };
    found.sort_by_key(distance);
    found.first().copied()
}

/// How many of `name` the player's main list holds.
pub(crate) fn count_of(client: &TestClient, name: &str) -> u32 {
    client.session().inventory().list("main").map_or(0, |l| {
        l.items
            .iter()
            .filter(|i| i.name == name)
            .map(|i| u32::from(i.count))
            .sum()
    })
}

/// Gets one `item` with `/giveme` and holds it.
pub(crate) async fn wield(client: &mut TestClient, item: &str) {
    wait_until(client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    let before = count_of(client, item);
    client.send_command("giveme", item).await.unwrap();
    wait_until(client, item, |c| count_of(c, item) > before).await;
    let slot = client
        .session()
        .inventory()
        .list("main")
        .and_then(|l| l.items.iter().position(|i| i.name == item))
        .unwrap();
    assert!(slot < 8, "{item} is not in the hotbar");
    client
        .set_wield_index(u16::try_from(slot).unwrap())
        .await
        .unwrap();
    wait_until(client, "the wielded item", |c| {
        c.session().wielded_item().is_some_and(|i| i.name == item)
    })
    .await;
}

/// Walks to a place near `target`, close enough to dig it, unless the player
/// already is.
pub(crate) async fn go_beside(client: &mut TestClient, target: V3s16) {
    if client.session().in_reach(target) == Ok(Some(true)) {
        return;
    }
    let here = cell_of(client.session().player().position().unwrap());
    let mut goals: Vec<V3s16> = (-2..=2i16)
        .flat_map(|dz| (-2..=2i16).map(move |dx| (dx, dz)))
        .filter(|&d| d != (0, 0))
        .flat_map(|(dx, dz)| standing_places(client, target.x + dx, target.z + dz, target.y, 2))
        .collect();
    goals.sort_by_key(|g| (g.x - here.x).abs() + (g.y - here.y).abs() + (g.z - here.z).abs());
    for goal in goals {
        if goal == here {
            return;
        }
        if let Ok(path) = client.find_path(goal, &PathOptions::default()) {
            let (arrived, _) = follow(client, path, Duration::from_secs(30)).await;
            assert!(arrived, "never got beside {target:?}");
            return;
        }
    }
    panic!("no way beside {target:?} from {here:?}");
}

/// Digs `pos` and waits until it is gone and one more `drop` is in the
/// inventory.
pub(crate) async fn dig_and_collect(client: &mut TestClient, pos: V3s16, drop: &str) {
    let node = node_at(client, pos).unwrap();
    let before = count_of(client, drop);
    let params = client
        .dig(pos)
        .await
        .unwrap_or_else(|e| panic!("cannot dig {node} at {pos:?}: {e}"));
    println!("digging {node} at {pos:?}: {:.2} s", params.time);
    wait_until(client, &format!("{node} to give {drop}"), |c| {
        node_at(c, pos).as_deref() == Some("air") && count_of(c, drop) > before
    })
    .await;
}

/// Walks the player along `path` with the library's physics, every 0.09 s as
/// the server wants positions. Returns whether it got there and how many
/// times the server moved the player back on the way.
pub(crate) async fn follow(
    client: &mut TestClient,
    path: Vec<V3s16>,
    max: Duration,
) -> (bool, usize) {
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
pub(crate) const SURVEYED_WORLD: &str = "v7 1556048334370418324";

/// Where places found by a search are kept between runs. Delete it to search
/// again.
pub(crate) const FOUND_PLACES: &str =
    concat!(env!("CARGO_TARGET_TMPDIR"), "/generated-world-places.txt");

/// A kind of place a test needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Hills that rise well above water.
    HillsAndWater,
    /// Water beside flat ground.
    Water,
    /// A forest.
    Forest,
}

impl Place {
    pub(crate) const ALL: [Self; 3] = [Self::HillsAndWater, Self::Water, Self::Forest];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::HillsAndWater => "hills_and_water",
            Self::Water => "water",
            Self::Forest => "forest",
        }
    }

    /// Where a survey of [`SURVEYED_WORLD`] found it, as `x`, `z`.
    pub(crate) fn surveyed(self) -> (i16, i16) {
        match self {
            Self::HillsAndWater => (-192, 160),
            Self::Water => (-128, 128),
            Self::Forest => (-144, 256),
        }
    }

    /// Whether what is around a place makes it one of these.
    pub(crate) fn fits(self, around: &Surroundings) -> bool {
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
pub(crate) struct Surroundings {
    water: usize,
    trees: usize,
    ground: usize,
    highest_ground: i16,
}

pub(crate) const LOOK_RADIUS: i16 = 24;

/// The heights searched for the top of a column: from sea level (1) down a
/// little and up to the highest hills.
pub(crate) const LOOK_HEIGHTS: std::ops::RangeInclusive<i16> = -20..=100;

pub(crate) fn look_around(client: &TestClient, x: i16, z: i16) -> Surroundings {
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
/// there, floating: do not walk until landed. Returns whether the map below
/// came.
pub(crate) async fn visit(client: &mut TestClient, x: i16, z: i16) -> bool {
    client
        .send_command("teleport", &format!("{x},{VISIT_HEIGHT},{z}"))
        .await
        .unwrap();
    wait_until(client, "the teleport", |c| {
        c.session().player().position().is_some_and(|p| {
            // the height too: a player already at `x`, `z` has not
            // been moved yet
            (p.x - f32::from(x)).abs() < 1.0
                && (p.y - f32::from(VISIT_HEIGHT)).abs() < 1.0
                && (p.z - f32::from(z)).abs() < 1.0
        })
    })
    .await;
    // the teleport sets which way the player looks too
    client.set_look(90.0, 0.0);
    // first something under the player, in the column below, which is
    // always in sight (some blocks of air over the sea never come); a server
    // still making the land may take a while
    let topped = |c: &TestClient| {
        LOOK_HEIGHTS
            .rev()
            .any(|y| node_at(c, V3s16 { x, y, z }).is_some_and(|n| n != "air"))
    };
    let below = timeout(Duration::from_secs(30), async {
        while !topped(client) {
            client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await;
    if below.is_err() {
        println!("no map came below {x} {z}");
        return false;
    }
    // then the rest, until it stops coming; what is out of sight (the view
    // is a cone) or behind a hill never does
    let mut last = client.session().world().block_count();
    loop {
        settle(client, Duration::from_millis(1500)).await;
        let count = client.session().world().block_count();
        if count == last {
            break;
        }
        last = count;
    }
    true
}

/// Above the highest hills near spawn (100), and within
/// [`Config::view_range`] of sea level.
pub(crate) const VISIT_HEIGHT: i16 = 104;

/// Where to find `place`: the surveyed one if the world is still the one it
/// was found in and it still looks right, else one an earlier search kept in
/// [`FOUND_PLACES`] if it still looks right, else one found by searching
/// outward from spawn, which is kept there for later runs.
pub(crate) async fn place_of(client: &mut TestClient, place: Place) -> (i16, i16) {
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
    if world == SURVEYED_WORLD {
        candidates.push(place.surveyed());
    }
    if let Some(found) = read_found_places(&world) {
        candidates.extend(found.get(place.key()).copied());
    }
    for (x, z) in candidates {
        if visit(client, x, z).await && place.fits(&look_around(client, x, z)) {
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
pub(crate) async fn search(
    client: &mut TestClient,
) -> std::collections::BTreeMap<String, (i16, i16)> {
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
        if !visit(client, x, z).await {
            continue;
        }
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

pub(crate) const SEARCH_RADIUS: i16 = 512;
pub(crate) const SEARCH_STEP: usize = 64;

/// The places in [`FOUND_PLACES`], if it was written for `world`. Its first
/// line is `world` and the map generator and seed; each other line a
/// [`Place::key`] and the place's `x` and `z`.
pub(crate) fn read_found_places(
    world: &str,
) -> Option<std::collections::BTreeMap<String, (i16, i16)>> {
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

pub(crate) fn write_found_places(
    world: &str,
    found: &std::collections::BTreeMap<String, (i16, i16)>,
) {
    let mut text = format!("world {world}\n");
    for (key, (x, z)) in found {
        text += &format!("{key} {x} {z}\n");
    }
    std::fs::write(FOUND_PLACES, text).expect("could not keep the places found");
}

/// Asks the test mod for the nearest `node` under the player, at most
/// `radius` away and no lower than `lowest`, with a place to stand beside it,
/// and returns both.
pub(crate) async fn find_node(
    client: &mut TestClient,
    node: &str,
    radius: u16,
    lowest: i16,
) -> (V3s16, V3s16) {
    client
        .send_command("ft_find_node", &format!("{node} {radius} {lowest}"))
        .await
        .unwrap();
    // the answer comes once the server has made the area, which takes a while
    let line = timeout(Duration::from_secs(120), async {
        loop {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            if let Event::Chat { message, .. } = event
                && message.starts_with("ferris_test: ")
            {
                return message;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no answer to /ft_find_node {node}"));
    let line = line
        .strip_prefix("ferris_test: found ")
        .unwrap_or_else(|| panic!("no {node} found: {line:?}"));
    let n: Vec<i16> = line
        .split(|c: char| !(c == '-' || c.is_ascii_digit()))
        .filter_map(|w| w.parse().ok())
        .collect();
    let [x, y, z, sx, sy, sz] = n[..] else {
        panic!("cannot read {line:?}");
    };
    (
        V3s16 { x, y, z },
        V3s16 {
            x: sx,
            y: sy,
            z: sz,
        },
    )
}

/// Asks the test mod for the nearest `node` under at least `depth` nodes of
/// solid rock (`/ft_buried`), and returns it and the node `depth` above it.
/// With `carve`, that node and the one over it are made air, for a player to
/// stand in. The search is from where the player is, which should be a bot
/// of its own: what it saw of the place stays in its map.
pub(crate) async fn find_buried(
    client: &mut TestClient,
    node: &str,
    depth: i16,
    carve: bool,
) -> (V3s16, V3s16) {
    let carve = if carve { " carve" } else { "" };
    client
        .send_command("ft_buried", &format!("{node} {depth}{carve}"))
        .await
        .unwrap();
    // the answer comes once the server has made the area, which takes a while
    let line = timeout(Duration::from_secs(180), async {
        loop {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            if let Event::Chat { message, .. } = event
                && message.starts_with("ferris_test: ")
            {
                return message;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no answer to /ft_buried {node}"));
    let line = line
        .strip_prefix("ferris_test: buried ")
        .unwrap_or_else(|| panic!("no {node} buried {depth} deep: {line:?}"));
    let n: Vec<i16> = line
        .split(|c: char| !(c == '-' || c.is_ascii_digit()))
        .filter_map(|w| w.parse().ok())
        .collect();
    let [x, y, z, tx, ty, tz] = n[..] else {
        panic!("cannot read {line:?}");
    };
    (
        V3s16 { x, y, z },
        V3s16 {
            x: tx,
            y: ty,
            z: tz,
        },
    )
}

/// Teleports the player to `feet` (into rock, say: the server allows it) and
/// waits until it is there.
pub(crate) async fn teleport_to(client: &mut TestClient, feet: V3s16) {
    client
        .send_command("teleport", &format!("{},{},{}", feet.x, feet.y, feet.z))
        .await
        .unwrap();
    wait_until(client, "the teleport", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| cell_of(p) == feet)
    })
    .await;
}
