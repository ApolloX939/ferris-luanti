//! The long-term memory, on SQLite always and on PostgreSQL when asked (see
//! `docker/postgres-test`).

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_storage::block::StoredBlock;
use ferris_luanti_storage::memory::{Memory, StorageError};

/// A name no other test or run uses.
fn unique(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{tag}-{}-{nanos}", std::process::id())
}

/// A SQLite database in a file of its own.
fn sqlite(tag: &str) -> String {
    let path = std::env::temp_dir().join(unique(&format!("ferris-luanti-{tag}")));
    format!("sqlite:{}.db", path.display())
}

fn postgres() -> String {
    std::env::var("FERRIS_LUANTI_TEST_POSTGRES")
        .unwrap_or_else(|_| "postgres://postgres@127.0.0.1:30432/ferris".to_string())
}

/// A block of one node, named `name`.
fn block_of(name: &str, last_seen: u64) -> StoredBlock {
    StoredBlock::capture(&MapBlock::filled(Node::new(7)), |_| Some(name), last_seen)
}

fn at(x: i16, y: i16, z: i16) -> V3s16 {
    V3s16 { x, y, z }
}

/// What every database must do. `url` is shared by two servers' memories only
/// if `shared`.
async fn blocks_are_kept(url: &str) {
    let server = unique("server");
    let memory = Memory::open(url, &server).await.unwrap();
    assert_eq!(memory.block(at(0, 0, 0)).await.unwrap(), None);

    let stone = block_of("default:stone", 100);
    memory
        .put_blocks(&[
            (at(0, 0, 0), stone.clone()),
            (at(-5, 2, 3), block_of("air", 200)),
        ])
        .await
        .unwrap();
    assert_eq!(memory.block(at(0, 0, 0)).await.unwrap(), Some(stone));

    // what was seen later replaces it, what was seen earlier does not
    let dirt = block_of("default:dirt", 300);
    memory
        .put_blocks(&[(at(0, 0, 0), dirt.clone())])
        .await
        .unwrap();
    memory
        .put_blocks(&[(at(0, 0, 0), block_of("old", 50))])
        .await
        .unwrap();
    assert_eq!(memory.block(at(0, 0, 0)).await.unwrap(), Some(dirt));

    // an area, and only what was seen recently enough
    let positions = |found: Vec<(V3s16, StoredBlock)>| {
        let mut all: Vec<_> = found.into_iter().map(|(p, _)| (p.x, p.y, p.z)).collect();
        all.sort_unstable();
        all
    };
    let wide = (at(-10, -10, -10), at(10, 10, 10));
    let all = memory.blocks_in(wide.0, wide.1, 0).await.unwrap();
    assert_eq!(positions(all), [(-5, 2, 3), (0, 0, 0)]);
    let recent = memory.blocks_in(wide.0, wide.1, 250).await.unwrap();
    assert_eq!(positions(recent), [(0, 0, 0)]);
    let near = memory
        .blocks_in(at(-1, -1, -1), at(1, 1, 1), 0)
        .await
        .unwrap();
    assert_eq!(positions(near), [(0, 0, 0)]);

    // seeing it again without a change
    memory.touch_blocks(&[at(-5, 2, 3)], 900).await.unwrap();
    let seen = memory.block(at(-5, 2, 3)).await.unwrap().unwrap();
    assert_eq!(seen.last_seen, 900);

    // another server's memory is its own
    memory.close().await;
    let other = Memory::open(url, &unique("other")).await.unwrap();
    assert_eq!(other.block(at(0, 0, 0)).await.unwrap(), None);
    other.close().await;
    // and this one is still there
    let again = Memory::open(url, &server).await.unwrap();
    assert!(again.block(at(0, 0, 0)).await.unwrap().is_some());
    again.close().await;
}

#[tokio::test]
async fn sqlite_keeps_blocks() {
    blocks_are_kept(&sqlite("blocks")).await;
}

#[tokio::test]
async fn a_sqlite_file_serves_one_bot_at_a_time() {
    let url = sqlite("lock");
    let first = Memory::open(&url, "server").await.unwrap();
    let second = Memory::open(&url, "server").await;
    assert!(matches!(second, Err(StorageError::InUse)), "{second:?}");
    first.close().await;
    Memory::open(&url, "server").await.unwrap().close().await;
}

#[tokio::test]
async fn other_kinds_of_url_are_refused() {
    let opened = Memory::open("mysql://localhost/x", "server").await;
    assert!(
        matches!(opened, Err(StorageError::UnknownUrl)),
        "{opened:?}"
    );
}

#[tokio::test]
#[ignore = "needs the PostgreSQL from docker/postgres-test"]
async fn postgres_keeps_blocks() {
    blocks_are_kept(&postgres()).await;
}

#[tokio::test]
#[ignore = "needs the PostgreSQL from docker/postgres-test"]
async fn postgres_is_shared_by_several_bots() {
    let (url, server) = (postgres(), unique("shared"));
    let (first, second) = tokio::join!(Memory::open(&url, &server), Memory::open(&url, &server));
    let (first, second) = (first.unwrap(), second.unwrap());
    let stone = block_of("default:stone", 100);
    first
        .put_blocks(&[(at(1, 1, 1), stone.clone())])
        .await
        .unwrap();
    assert_eq!(second.block(at(1, 1, 1)).await.unwrap(), Some(stone));
}
