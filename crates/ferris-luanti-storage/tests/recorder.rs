//! Recording from a real server: needs the Luanti server from
//! `docker/luanti-test`.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::session::{Config, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use ferris_luanti_storage::memory::Memory;
use ferris_luanti_storage::recorder::Recorder;

#[tokio::test]
#[ignore = "needs the Luanti test server"]
async fn live_the_map_a_bot_sees_is_remembered() {
    let server = std::env::var("FERRIS_LUANTI_TEST_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30010".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("ferris-luanti-live-{nanos}.db"));
    let url = format!("sqlite:{}", path.display());
    let memory = Arc::new(Memory::open(&url, "test").await.unwrap());
    // changed blocks are written at once, as nothing here waits for them
    let recorder = Recorder::start(memory.clone()).save_changes_every(Duration::ZERO);

    let mut config = Config::new(format!("m{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    client.set_observer(recorder.observer());
    client.wait_ready().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while client.next_event().await.unwrap().is_some() {}
    })
    .await;
    recorder.flush().await.unwrap();

    // every block the bot has is remembered, with the same node names
    let session = client.session();
    let blocks: Vec<_> = session.world().blocks().collect();
    assert!(!blocks.is_empty());
    for (pos, block) in &blocks {
        let stored = memory.block(*pos).await.unwrap().expect("remembered");
        assert!(stored.last_seen > 1_700_000_000);
        let first = V3s16 { x: 0, y: 0, z: 0 };
        assert_eq!(
            Some(stored.node_name(first)),
            session.node_name(block.node(first).content),
            "{pos:?}"
        );
    }
    println!("{} blocks remembered", blocks.len());
    client.disconnect().await.unwrap();
    recorder.finish().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the unified_inventory server from docker/mods-test"]
async fn live_a_recipe_that_is_looked_up_is_remembered() {
    use ferris_luanti_session::command::ReplyTiming;

    let server = std::env::var("FERRIS_LUANTI_UNIFIED_INVENTORY_SERVER")
        .unwrap_or_else(|_| "127.0.0.1:30012".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("ferris-luanti-recipe-{nanos}.db"));
    let url = format!("sqlite:{}", path.display());
    let memory = Arc::new(Memory::open(&url, "test").await.unwrap());
    let recorder = Recorder::start(memory.clone());

    let mut config = Config::new(format!("k{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server, config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the server; is docker/mods-test running?");
    client.set_observer(recorder.observer());
    client.wait_ready().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while client.next_event().await.unwrap().is_some() {}
    })
    .await;

    let read = client
        .unified_inventory()
        .recipes("default:pick_wood", ReplyTiming::default())
        .await
        .unwrap();
    assert!(!read.is_empty());
    recorder.flush().await.unwrap();
    let (kept, seen) = memory.recipes("default:pick_wood").await.unwrap().unwrap();
    assert_eq!(kept, read);
    assert!(seen > 1_700_000_000);
    client.disconnect().await.unwrap();
    recorder.finish().await.unwrap();
}
