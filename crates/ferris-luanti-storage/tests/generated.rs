//! Long-term memory on the generated-world test server: needs the
//! `generated` server from `docker/luanti-test`:
//!
//! ```sh
//! cargo test -p ferris-luanti-storage --test generated -- --ignored --test-threads=1
//! ```
//!
//! The helpers are the session crate's, in its `tests/common`.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../ferris-luanti-session/tests/common/generated_world.rs"]
mod generated_world;

use std::sync::Arc;
use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::path::PathOptions;
use ferris_luanti_storage::memory::Memory;
use ferris_luanti_storage::recorder::Recorder;
use generated_world::*;

#[tokio::test]
#[ignore = "needs the generated-world test server"]
async fn live_a_way_over_remembered_hills_is_found_and_walked() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("ferris-luanti-generated-{nanos}.db"));
    let memory = Arc::new(
        Memory::open(&format!("sqlite:{}", path.display()), "generated")
            .await
            .unwrap(),
    );
    let recorder = Recorder::start(memory.clone());

    // one bot looks over the hills, and its map is remembered
    let mut scout = join("scout").await;
    scout.set_observer(recorder.observer());
    let (x, z) = place_of(&mut scout, Place::HillsAndWater).await;
    let start = land(&mut scout, x, z).await;
    let (goal, _) =
        climb_from(&mut scout, start).unwrap_or_else(|| panic!("no goal up a hill near {start:?}"));
    scout.disconnect().await.unwrap();
    recorder.flush().await.unwrap();

    // another, which the server sends only the block it is in, finds the way
    // by what was remembered
    let mut walker = join_with_view_range("walker", 0).await;
    walker
        .send_command("teleport", &format!("{},{},{}", start.x, start.y, start.z))
        .await
        .unwrap();
    wait_until(&mut walker, "the start", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| cell_of(p) == start)
    })
    .await;
    let blocks = |p: V3s16| V3s16 {
        x: p.x.div_euclid(16),
        y: p.y.div_euclid(16),
        z: p.z.div_euclid(16),
    };
    let (a, b) = (blocks(start), blocks(goal));
    let min = V3s16 {
        x: a.x.min(b.x) - 1,
        y: a.y.min(b.y) - 1,
        z: a.z.min(b.z) - 1,
    };
    let max = V3s16 {
        x: a.x.max(b.x) + 1,
        y: a.y.max(b.y) + 1,
        z: a.z.max(b.z) + 1,
    };
    let session = walker.session();
    let remembered = memory
        .map_in(min, max, 0, |name| {
            session.node_defs().and_then(|d| d.id_of(name))
        })
        .await
        .unwrap();
    println!(
        "{} blocks remembered between {start:?} and {goal:?}",
        remembered.len()
    );
    assert!(
        walker.find_path(goal, &PathOptions::default()).is_err(),
        "the goal is in sight without memory"
    );
    let way = walker
        .find_path_with(goal, &PathOptions::default(), &remembered)
        .expect("a way by memory");
    println!("{} places by memory", way.len());

    // and walks it once the server sends the map again
    walker.set_view_range(4);
    walker.set_look(20.0, 0.0);
    settle(&mut walker, Duration::from_secs(3)).await;
    let (arrived, moved_back) = follow(&mut walker, way, Duration::from_secs(60)).await;
    let p = walker.session().player().position().unwrap();
    assert!(arrived, "never reached {goal:?}: at {p:?}");
    assert_eq!(moved_back, 0, "the server moved the player back");
    walker.disconnect().await.unwrap();
    recorder.finish().await.unwrap();
    let _ = std::fs::remove_file(path);
}
