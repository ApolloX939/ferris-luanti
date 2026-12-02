//! The long-term memory, on SQLite always and on PostgreSQL when asked (see
//! `docker/postgres-test`).

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferris_luanti_proto::inventory::{Inventory, InventoryList, ItemStack};
use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::hostility::{Record, Subject, Verdict};
use ferris_luanti_session::mods::{Ingredient, Recipe};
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

/// A block with a chest at (1, 2, 3) within it holding `count` of `item`,
/// or an empty block if `count` is 0.
fn with_chest(item: &str, count: u16, last_seen: u64) -> StoredBlock {
    let mut block = MapBlock::filled(Node::new(7));
    if count > 0 {
        let mut inventory = Inventory::new();
        inventory.set_list(InventoryList {
            name: "main".into(),
            width: 8,
            items: vec![ItemStack::empty(), ItemStack::new(item, count)],
        });
        let metadata = NodeMetadata {
            inventory,
            ..NodeMetadata::default()
        };
        block.set_metadata(at(1, 2, 3), metadata);
    }
    StoredBlock::capture(&block, |_| Some("default:chest"), last_seen)
}

async fn inventories_are_kept(url: &str) {
    let memory = Memory::open(url, &unique("server")).await.unwrap();
    // block (-1, 0, 2) holds the node (-15, 2, 35)
    let chest = at(-15, 2, 35);
    let block = at(-1, 0, 2);
    assert!(memory.inventory_at(chest).await.unwrap().is_none());
    memory
        .put_blocks(&[(block, with_chest("default:diamond", 3, 100))])
        .await
        .unwrap();
    let (inventory, seen) = memory.inventory_at(chest).await.unwrap().unwrap();
    assert_eq!(seen, 100);
    assert_eq!(
        inventory.list("main").unwrap().items[1],
        ItemStack::new("default:diamond", 3)
    );

    let found = memory.find_items("default:diamond").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].position, found[0].count, found[0].last_seen),
        (chest, 3, 100)
    );
    assert!(memory.find_items("default:dirt").await.unwrap().is_empty());

    memory.touch_blocks(&[block], 150).await.unwrap();
    assert_eq!(memory.inventory_at(chest).await.unwrap().unwrap().1, 150);
    // an older sight of the block changes nothing
    memory
        .put_blocks(&[(block, with_chest("default:dirt", 9, 120))])
        .await
        .unwrap();
    assert!(memory.find_items("default:dirt").await.unwrap().is_empty());
    // and once the chest is seen to be gone, so is its inventory
    memory
        .put_blocks(&[(block, with_chest("", 0, 200))])
        .await
        .unwrap();
    assert!(memory.inventory_at(chest).await.unwrap().is_none());
    memory.close().await;
}

#[tokio::test]
async fn sqlite_keeps_inventories() {
    inventories_are_kept(&sqlite("inventories")).await;
}

#[tokio::test]
#[ignore = "needs the PostgreSQL from docker/postgres-test"]
async fn postgres_keeps_inventories() {
    inventories_are_kept(&postgres()).await;
}

async fn hostility_adds_up(url: &str) {
    let server = unique("server");
    let memory = Memory::open(url, &server).await.unwrap();
    let zombie = Subject::Entity("mobs:zombie".into());
    let bob = Subject::Player("zombie".into());
    assert!(memory.hostility().await.unwrap().is_empty());

    // blame from several hits (and bots) is added, not replaced
    memory.add_blame(&zombie, 0.5).await.unwrap();
    memory.add_blame(&zombie, 1.0).await.unwrap();
    memory.add_blame(&bob, 0.25).await.unwrap();
    let record = |suspicion, hits, verdict| Record {
        suspicion,
        hits,
        verdict,
    };
    assert_eq!(
        memory.hostility().await.unwrap(),
        [
            (zombie.clone(), record(1.5, 2, None)),
            (bob.clone(), record(0.25, 1, None)),
        ]
    );

    memory
        .set_verdict(&zombie, Some(Verdict::Safe))
        .await
        .unwrap();
    // a verdict can come before anything was seen
    let sheep = Subject::Entity("mobs:sheep".into());
    memory
        .set_verdict(&sheep, Some(Verdict::Hostile))
        .await
        .unwrap();
    memory.forget_subject(&bob).await.unwrap();
    assert_eq!(
        memory.hostility().await.unwrap(),
        [
            (sheep, record(0.0, 0, Some(Verdict::Hostile))),
            (zombie, record(1.5, 2, Some(Verdict::Safe))),
        ]
    );
    let mut learned = ferris_luanti_session::hostility::Hostility::default();
    memory.restore_hostility(&mut learned).await.unwrap();
    assert_eq!(learned.records().count(), 2);
    memory.close().await;
}

#[tokio::test]
async fn sqlite_adds_up_hostility() {
    hostility_adds_up(&sqlite("hostility")).await;
}

#[tokio::test]
#[ignore = "needs the PostgreSQL from docker/postgres-test"]
async fn postgres_adds_up_hostility() {
    hostility_adds_up(&postgres()).await;
}

#[tokio::test]
async fn a_remembered_area_comes_back_as_a_map_with_the_ids_of_now() {
    let memory = Memory::open(&sqlite("map"), "server").await.unwrap();
    memory
        .put_blocks(&[
            (at(0, 0, 0), block_of("default:stone", 100)),
            (at(1, 0, 0), block_of("default:dirt", 500)),
        ])
        .await
        .unwrap();
    let ids = |name: &str| (name == "default:stone").then_some(40);
    let all = memory
        .map_in(at(0, 0, 0), at(1, 0, 0), 0, ids)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[&at(0, 0, 0)].node(at(3, 3, 3)).content, 40);
    // only what was seen recently enough to be trusted
    let recent = memory
        .map_in(at(0, 0, 0), at(1, 0, 0), 200, ids)
        .await
        .unwrap();
    assert_eq!(recent.keys().collect::<Vec<_>>(), [&at(1, 0, 0)]);
    memory.close().await;
}

async fn recipes_are_kept(url: &str) {
    let memory = Memory::open(url, &unique("server")).await.unwrap();
    assert_eq!(memory.recipes("default:stick").await.unwrap(), None);
    let recipe = |count| Recipe {
        method: "Crafting".into(),
        output: ("default:stick".into(), count),
        width: 2,
        ingredients: vec![
            Some((Ingredient::Group("wood".into()), 1)),
            None,
            // some games take many of a thing in one cell
            Some((Ingredient::Item("default:wood".into()), 8)),
            None,
        ],
    };
    memory
        .put_recipes("default:stick", &[recipe(4), recipe(2)], 100)
        .await
        .unwrap();
    assert_eq!(
        memory.recipes("default:stick").await.unwrap(),
        Some((vec![recipe(4), recipe(2)], 100))
    );
    // a later look replaces it, an earlier one does not
    memory.put_recipes("default:stick", &[], 200).await.unwrap();
    memory
        .put_recipes("default:stick", &[recipe(1)], 150)
        .await
        .unwrap();
    // knowing there is no recipe is knowing something
    assert_eq!(
        memory.recipes("default:stick").await.unwrap(),
        Some((Vec::new(), 200))
    );
    assert_eq!(memory.known_recipes().await.unwrap(), ["default:stick"]);
    memory.close().await;
}

#[tokio::test]
async fn sqlite_keeps_recipes() {
    recipes_are_kept(&sqlite("recipes")).await;
}

#[tokio::test]
#[ignore = "needs the PostgreSQL from docker/postgres-test"]
async fn postgres_keeps_recipes() {
    recipes_are_kept(&postgres()).await;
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
