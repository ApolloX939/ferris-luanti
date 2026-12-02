//! Writing what a bot sees to its memory, as it arrives.
//!
//! ```no_run
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! use std::sync::Arc;
//! use ferris_luanti_session::client::Client;
//! use ferris_luanti_session::srp::SrpLogin;
//! use ferris_luanti_session::session::Config;
//! use ferris_luanti_storage::memory::Memory;
//! use ferris_luanti_storage::recorder::Recorder;
//!
//! let memory = Arc::new(Memory::open("sqlite:bot.db", "my server").await?);
//! let recorder = Recorder::start(memory.clone());
//! let config = Config::new("bot");
//! let mut client = Client::connect("127.0.0.1:30000", config, SrpLogin::new("pw")).await?;
//! // what other bots, or earlier runs, learned about attackers
//! memory.restore_hostility(client.hostility_mut()).await?;
//! client.set_observer(recorder.observer());
//! while client.next_event().await?.is_some() {}
//! // saves what changed in the last moments, even if the server closed the
//! // connection
//! client.disconnect().await?;
//! recorder.finish().await?;
//! # Ok(())
//! # }
//! ```
//!
//! Map blocks (with their inventories), the blame for hits, and recipes as
//! they are read from a crafting guide are recorded. A block that changes
//! is written at most once in
//! [`save_changes_every`](Recorder::save_changes_every), whatever the number
//! of changes, or when the client forgets it or [`Client::disconnect`]s, if
//! that comes first. So call `disconnect` when the events end too, whatever
//! the reason: it still finds the world. Without it, the changes of the last
//! [`save_changes_every`](Recorder::save_changes_every) are lost with the
//! connection. The blocks that did not change are only noted as seen, all
//! together, every 30 seconds.
//!
//! [`Client::disconnect`]: ferris_luanti_session::client::Client::disconnect
//! What a program says about attackers is not: tell
//! [`Memory::set_verdict`] as well.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ferris_luanti_proto::map::block_pos_of;
use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::hostility::{Subject, Verdict};
use ferris_luanti_session::mods::Recipe;
use ferris_luanti_session::session::{AuthProvider, Event, Session};
use ferris_luanti_session::world::World;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use crate::block::StoredBlock;
use crate::memory::{Memory, StorageError};

/// How long changes wait to be written together.
const DEFAULT_INTERVAL: Duration = Duration::from_secs(1);

/// Blocks waiting that are written without waiting longer.
const BATCH_BLOCKS: usize = 64;

/// How long a changed block waits before it is captured: a block that changes
/// all the time is then written once in that time, not on every change.
const DEFAULT_SAVE_EVERY: Duration = Duration::from_secs(15);

/// How often the blocks a bot still has are noted as seen: the server only
/// sends a block again when it changes.
const TOUCH_EVERY: Duration = Duration::from_secs(30);

/// The blocks that changed and are not captured yet.
struct Marks {
    every: Duration,
    changed: HashSet<V3s16>,
    /// When the first of them is captured.
    due: Option<Instant>,
}

impl Marks {
    fn new(every: Duration) -> Self {
        Self {
            every,
            changed: HashSet::new(),
            due: None,
        }
    }

    /// Notes what an event changed and returns the blocks to write now: those
    /// it forgot, which the world no longer has so they come first, and the
    /// rest if their time has come, or the client is leaving.
    fn on_event<'a>(
        &mut self,
        event: &Event,
        world: &World,
        name_of: impl Fn(u16) -> Option<&'a str>,
        at: Instant,
        seen: u64,
    ) -> Vec<Change> {
        self.mark(event, at);
        if matches!(event, Event::Disconnecting) {
            // the last chance: what waits is due now
            self.due = self.due.map(|_| at);
        }
        let mut changes = self.take_forgotten(event, &name_of, seen);
        changes.extend(self.take_due(world, &name_of, at, seen));
        changes
    }

    /// Notes the block an event changed, if it did.
    fn mark(&mut self, event: &Event, at: Instant) {
        let pos = match event {
            Event::BlockReceived { pos } => *pos,
            Event::NodeChanged { pos, .. } | Event::NodeMetadataChanged { pos } => {
                block_pos_of(*pos)
            }
            _ => return,
        };
        self.changed.insert(pos);
        self.due.get_or_insert(at + self.every);
    }

    /// The marked blocks, captured, once it is time; none before. A block the
    /// world no longer has is left out.
    fn take_due<'a>(
        &mut self,
        world: &World,
        name_of: impl Fn(u16) -> Option<&'a str>,
        at: Instant,
        seen: u64,
    ) -> Vec<Change> {
        if self.due.is_none_or(|due| at < due) {
            return Vec::new();
        }
        self.due = None;
        std::mem::take(&mut self.changed)
            .into_iter()
            .filter_map(|pos| {
                let block = world.block(pos)?;
                let stored = StoredBlock::capture(block, &name_of, seen);
                Some(Change::Block(pos, Box::new(stored)))
            })
            .collect()
    }

    /// The marked blocks among those an event says were forgotten, captured
    /// from the event, as the world no longer has them. They are no longer
    /// marked.
    fn take_forgotten<'a>(
        &mut self,
        event: &Event,
        name_of: impl Fn(u16) -> Option<&'a str>,
        seen: u64,
    ) -> Vec<Change> {
        let Event::BlocksForgotten { blocks } = event else {
            return Vec::new();
        };
        let saved = blocks
            .iter()
            .filter(|(pos, _)| self.changed.remove(pos))
            .map(|(pos, block)| {
                let stored = StoredBlock::capture(block, &name_of, seen);
                Change::Block(*pos, Box::new(stored))
            })
            .collect();
        if self.changed.is_empty() {
            self.due = None;
        }
        saved
    }

    /// The loaded blocks that are not marked: what is still as it was
    /// remembered, so that it can be noted as seen.
    fn unchanged(&self, world: &World) -> Vec<V3s16> {
        world
            .blocks()
            .map(|(pos, _)| pos)
            .filter(|pos| !self.changed.contains(pos))
            .collect()
    }
}

/// Something to remember, or a request to the writer.
enum Change {
    Block(V3s16, Box<StoredBlock>),
    Touch(Vec<V3s16>, u64),
    Blame(Subject, f32),
    Recipes(String, Vec<Recipe>, u64),
    Flush(oneshot::Sender<Result<(), StorageError>>),
}

/// Changes not yet written.
#[derive(Default)]
struct Pending {
    blocks: HashMap<V3s16, StoredBlock>,
    touched: HashMap<V3s16, u64>,
    blame: Vec<(Subject, f32)>,
    recipes: HashMap<String, (Vec<Recipe>, u64)>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.blocks.is_empty()
            && self.touched.is_empty()
            && self.blame.is_empty()
            && self.recipes.is_empty()
    }

    async fn write(&mut self, memory: &Memory) -> Result<(), StorageError> {
        let pending = std::mem::take(self);
        let blocks: Vec<_> = pending.blocks.into_iter().collect();
        if !blocks.is_empty() {
            memory.put_blocks(&blocks).await?;
        }
        // one transaction for each time, not for each block
        let mut touched: BTreeMap<u64, Vec<V3s16>> = BTreeMap::new();
        for (pos, seen) in pending.touched {
            touched.entry(seen).or_default().push(pos);
        }
        for (seen, positions) in touched {
            memory.touch_blocks(&positions, seen).await?;
        }
        for (subject, share) in pending.blame {
            memory.add_blame(&subject, share).await?;
        }
        for (item, (recipes, seen)) in pending.recipes {
            memory.put_recipes(&item, &recipes, seen).await?;
        }
        Ok(())
    }
}

/// The writer's task: gathers changes and writes them in batches.
async fn write_changes(
    memory: Arc<Memory>,
    mut changes: mpsc::UnboundedReceiver<Change>,
    interval: Duration,
) {
    let mut pending = Pending::default();
    let mut due = Instant::now();
    // the first failure since the last report
    let mut failed: Option<StorageError> = None;
    loop {
        let change = if pending.is_empty() {
            changes.recv().await
        } else if let Ok(change) = timeout_at(due, changes.recv()).await {
            change
        } else {
            failed = failed.or(pending.write(&memory).await.err());
            continue;
        };
        let was_empty = pending.is_empty();
        match change {
            Some(Change::Block(pos, block)) => {
                pending.blocks.insert(pos, *block);
            }
            Some(Change::Touch(positions, seen)) => {
                pending
                    .touched
                    .extend(positions.into_iter().map(|p| (p, seen)));
            }
            Some(Change::Blame(subject, share)) => pending.blame.push((subject, share)),
            Some(Change::Recipes(item, recipes, seen)) => {
                pending.recipes.insert(item, (recipes, seen));
            }
            Some(Change::Flush(done)) => {
                let written = pending.write(&memory).await;
                let result = failed.take().map_or(written, Err);
                let _ = done.send(result);
            }
            // nothing can send any more
            None => {
                let _ = pending.write(&memory).await;
                return;
            }
        }
        if pending.blocks.len() >= BATCH_BLOCKS {
            failed = failed.or(pending.write(&memory).await.err());
        } else if was_empty {
            due = Instant::now() + interval;
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Records what a client sees into a [`Memory`], in batches, from a task of its
/// own, so that the database never holds the connection up.
#[derive(Debug)]
pub struct Recorder {
    changes: mpsc::UnboundedSender<Change>,
    writer: JoinHandle<()>,
    save_every: Duration,
}

impl Recorder {
    /// Starts the writer. It must be called within a Tokio runtime.
    pub fn start(memory: Arc<Memory>) -> Self {
        Self::with_interval(memory, DEFAULT_INTERVAL)
    }

    /// [`start`](Self::start), writing what waits after `interval`.
    pub fn with_interval(memory: Arc<Memory>, interval: Duration) -> Self {
        let (changes, received) = mpsc::unbounded_channel();
        let writer = tokio::spawn(write_changes(memory, received, interval));
        Self {
            changes,
            writer,
            save_every: DEFAULT_SAVE_EVERY,
        }
    }

    /// How long a changed block waits before it is handed to the writer (15
    /// seconds unless set), for the [`observer`](Self::observer)s made
    /// after. A block that changes all the time is written once in that
    /// time. Checked as events arrive, so a quiet client may wait longer.
    #[must_use]
    pub fn save_changes_every(mut self, interval: Duration) -> Self {
        self.save_every = interval;
        self
    }

    fn send(&self, change: Change) {
        // the writer only stops once nothing can send
        let _ = self.changes.send(change);
    }

    /// What to give [`Client::set_observer`] so that what the client sees is
    /// recorded.
    ///
    /// [`Client::set_observer`]: ferris_luanti_session::client::Client::set_observer
    pub fn observer<A: AuthProvider>(&self) -> impl FnMut(&Session<A>, &Event) + Send + use<A> {
        let changes = self.changes.clone();
        let mut touched = Instant::now();
        let mut marks = Marks::new(self.save_every);
        move |session, event| {
            let at = Instant::now();
            let world = session.world();
            let name_of = |id| session.node_name(id);
            let blocks = marks.on_event(event, world, name_of, at, now());
            for change in blocks.into_iter().chain(changes_for(session, event)) {
                let _ = changes.send(change);
            }
            if touched.elapsed() >= TOUCH_EVERY {
                touched = Instant::now();
                // a changed block is noted as seen when it is written
                let _ = changes.send(Change::Touch(marks.unchanged(world), now()));
            }
        }
    }

    /// Writes what is waiting now. An error is the first since the last
    /// report; what could not be written is not tried again.
    pub async fn flush(&self) -> Result<(), StorageError> {
        let (done, result) = oneshot::channel();
        self.send(Change::Flush(done));
        result.await.unwrap_or(Ok(()))
    }

    /// Writes what is waiting and stops recording.
    pub async fn finish(self) -> Result<(), StorageError> {
        let result = self.flush().await;
        // an observer may still hold the channel open
        self.writer.abort();
        result
    }
}

/// What an event adds to the memory, other than the blocks it changed.
fn changes_for<A: AuthProvider>(session: &Session<A>, event: &Event) -> Vec<Change> {
    match event {
        Event::UnexplainedDamage { suspects, .. } => {
            // shared as `Hostility::observe_hit` shares it
            let blamed: BTreeSet<Subject> = suspects
                .iter()
                .filter_map(|&id| session.subject_of(id))
                .filter(|s| {
                    let known = session.hostility().record(s);
                    known.and_then(|r| r.verdict) != Some(Verdict::Safe)
                })
                .collect();
            let share = 1.0 / blamed.len().max(1) as f32;
            blamed
                .into_iter()
                .map(|s| Change::Blame(s, share))
                .collect()
        }
        Event::RecipesRead { item, recipes } => {
            vec![Change::Recipes(item.clone(), recipes.clone(), now())]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::map::{MapBlock, Node};
    use ferris_luanti_session::world::World;

    async fn memory(tag: &str) -> Arc<Memory> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ferris-luanti-{tag}-{nanos}.db"));
        let url = format!("sqlite:{}", path.display());
        Arc::new(Memory::open(&url, "server").await.unwrap())
    }

    fn block(last_seen: u64) -> StoredBlock {
        StoredBlock::capture(&MapBlock::filled(Node::new(7)), |_| Some("air"), last_seen)
    }

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn air(_: u16) -> Option<&'static str> {
        Some("air")
    }

    #[test]
    fn a_changed_block_is_captured_once_after_the_interval() {
        let far = V3s16 { x: 9, y: 9, z: 9 };
        let mut world = World::new();
        world.insert_block(AT, MapBlock::filled(Node::new(7)));
        world.insert_block(far, MapBlock::filled(Node::new(7)));
        let start = Instant::now();
        let mut marks = Marks::new(Duration::from_secs(15));
        // a block, then nodes and metadata in it, 16 to 31 along x and so on
        marks.mark(&Event::BlockReceived { pos: AT }, start);
        for x in 16..20 {
            let pos = V3s16 { x, y: 32, z: 48 };
            let node = Node::new(1);
            marks.mark(&Event::NodeChanged { pos, node }, start);
            marks.mark(&Event::NodeMetadataChanged { pos }, start);
        }
        let later = |s| start + Duration::from_secs(s);
        assert!(marks.take_due(&world, air, later(14), 5).is_empty());
        // what is not waiting is what the periodic note of sightings covers
        assert_eq!(marks.unchanged(&world), vec![far]);
        let due = marks.take_due(&world, air, later(15), 5);
        assert!(matches!(&due[..], [Change::Block(pos, _)] if *pos == AT));
        assert!(marks.take_due(&world, air, later(99), 5).is_empty());
        assert_eq!(marks.unchanged(&world).len(), 2);
    }

    #[test]
    fn a_changed_block_is_captured_when_it_is_forgotten() {
        let far = V3s16 { x: 9, y: 9, z: 9 };
        let start = Instant::now();
        let mut marks = Marks::new(Duration::from_secs(15));
        marks.mark(&Event::BlockReceived { pos: AT }, start);
        // the world no longer has either block: the event does
        let gone = MapBlock::filled(Node::new(7));
        let forgotten = Event::BlocksForgotten {
            blocks: vec![(AT, gone.clone()), (far, gone)],
        };
        let saved = marks.take_forgotten(&forgotten, air, 5);
        // only what changed is written; the other was the same as remembered
        assert!(matches!(&saved[..], [Change::Block(pos, _)] if *pos == AT));
        // and it is not captured again from a world that has no block
        let world = World::new();
        let later = start + Duration::from_secs(99);
        assert!(marks.take_due(&world, air, later, 5).is_empty());
        assert!(marks.take_forgotten(&forgotten, air, 5).is_empty());
    }

    #[test]
    fn a_block_forgotten_as_its_time_comes_is_not_lost() {
        let mut world = World::new();
        let start = Instant::now();
        let mut marks = Marks::new(Duration::from_secs(15));
        marks.mark(&Event::BlockReceived { pos: AT }, start);
        let forgotten = Event::BlocksForgotten {
            blocks: vec![(AT, MapBlock::filled(Node::new(7)))],
        };
        let later = start + Duration::from_secs(20);
        let saved = marks.on_event(&forgotten, &world, air, later, 5);
        assert!(matches!(&saved[..], [Change::Block(pos, _)] if *pos == AT));
        world.insert_block(AT, MapBlock::filled(Node::new(7)));
        assert!(marks.on_event(&forgotten, &world, air, later, 5).is_empty());
    }

    #[test]
    fn what_changed_is_captured_before_a_disconnect_whatever_the_time() {
        let mut world = World::new();
        world.insert_block(AT, MapBlock::filled(Node::new(7)));
        let start = Instant::now();
        let mut marks = Marks::new(Duration::from_secs(15));
        marks.mark(&Event::BlockReceived { pos: AT }, start);
        let soon = start + Duration::from_secs(1);
        let saved = marks.on_event(&Event::Disconnecting, &world, air, soon, 5);
        assert!(matches!(&saved[..], [Change::Block(pos, _)] if *pos == AT));
        // and nothing, when nothing changed
        assert!(
            marks
                .on_event(&Event::Disconnecting, &world, air, soon, 5)
                .is_empty()
        );
    }

    #[tokio::test]
    async fn changes_are_written_in_a_batch_after_the_interval() {
        let memory = memory("batch").await;
        let recorder = Recorder::with_interval(memory.clone(), Duration::from_millis(100));
        let zombie = Subject::Entity("mobs:zombie".into());
        recorder.send(Change::Block(AT, Box::new(block(10))));
        recorder.send(Change::Block(AT, Box::new(block(20))));
        recorder.send(Change::Blame(zombie.clone(), 0.5));
        assert_eq!(memory.block(AT).await.unwrap(), None, "not yet");
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(memory.block(AT).await.unwrap().unwrap().last_seen, 20);
        assert_eq!(memory.hostility().await.unwrap()[0].0, zombie);
        recorder.finish().await.unwrap();
    }

    #[tokio::test]
    async fn blocks_seen_together_are_noted_in_one_transaction() {
        let memory = memory("touch").await;
        let recorder = Recorder::with_interval(memory.clone(), Duration::from_secs(60));
        let positions: Vec<_> = (0..3).map(|x| V3s16 { x, y: 0, z: 0 }).collect();
        for &pos in &positions {
            recorder.send(Change::Block(pos, Box::new(block(10))));
        }
        recorder.flush().await.unwrap();
        let commits = memory.count_commits().await;
        recorder.send(Change::Touch(positions.clone(), 99));
        recorder.finish().await.unwrap();
        assert_eq!(commits.load(std::sync::atomic::Ordering::SeqCst), 1);
        for pos in positions {
            assert_eq!(memory.block(pos).await.unwrap().unwrap().last_seen, 99);
        }
    }

    #[tokio::test]
    async fn flushing_and_finishing_write_what_is_waiting() {
        let memory = memory("flush").await;
        let recorder = Recorder::with_interval(memory.clone(), Duration::from_secs(60));
        recorder.send(Change::Block(AT, Box::new(block(10))));
        recorder.flush().await.unwrap();
        assert!(memory.block(AT).await.unwrap().is_some());
        recorder.send(Change::Touch(vec![AT], 99));
        recorder.send(Change::Recipes("default:stick".into(), Vec::new(), 7));
        recorder.finish().await.unwrap();
        assert_eq!(memory.block(AT).await.unwrap().unwrap().last_seen, 99);
        assert_eq!(
            memory.recipes("default:stick").await.unwrap(),
            Some((Vec::new(), 7))
        );
    }
}
