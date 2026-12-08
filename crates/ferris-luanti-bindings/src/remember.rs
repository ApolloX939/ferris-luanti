//! Long-term memory: recording what the client sees, and reading it back.

use std::collections::HashMap;
use std::sync::Arc;

use ferris_luanti::client::Client;
use ferris_luanti::proto::map::{MapBlock, block_pos_of};
use ferris_luanti::proto::wire::V3s16;
use ferris_luanti::session::{AuthProvider, Event, Session};
use ferris_luanti::storage::memory::Memory;
use ferris_luanti::storage::recorder::Recorder;
use serde_json::{Value, json};

use crate::worker::{Answer, seconds};
use crate::{Failure, MemorySettings, Region, Request};

/// A client's long-term memory while it records.
pub(crate) struct Remembering {
    memory: Arc<Memory>,
    recorder: Recorder,
}

impl Remembering {
    pub(crate) async fn open(settings: &MemorySettings) -> Result<Self, Failure> {
        let every = settings.save_changes_every.map(seconds).transpose()?;
        let memory = Arc::new(Memory::open(&settings.url, &settings.name).await?);
        let mut recorder = Recorder::start(Arc::clone(&memory));
        if let Some(every) = every {
            recorder = recorder.save_changes_every(every);
        }
        Ok(Self { memory, recorder })
    }

    /// What to tell of everything the client sees.
    pub(crate) fn observer<A: AuthProvider>(
        &self,
    ) -> impl FnMut(&Session<A>, &Event) + Send + use<A> {
        self.recorder.observer()
    }

    /// Saves what is waiting and lets go of the database.
    pub(crate) async fn close(self) -> Result<(), Failure> {
        let saved = self.recorder.finish().await;
        if let Some(memory) = Arc::into_inner(self.memory) {
            memory.close().await;
        }
        Ok(saved?)
    }

    /// The remembered blocks of a region, as a path finder takes them.
    pub(crate) async fn map<A: AuthProvider>(
        &self,
        client: &Client<A>,
        region: Region,
    ) -> Result<HashMap<V3s16, MapBlock>, Failure> {
        let defs = client.session().node_defs();
        let id_of = |name: &str| defs.and_then(|d| d.id_of(name));
        let Region {
            min,
            max,
            seen_since,
        } = region;
        Ok(self.memory.map_in(min, max, seen_since, id_of).await?)
    }

    /// Answers a request about what is remembered.
    pub(crate) async fn read<A: AuthProvider>(
        &self,
        client: &Client<A>,
        request: Request,
    ) -> Answer {
        match request {
            Request::FlushMemory => {
                self.recorder.flush().await?;
                Ok(Value::Null)
            }
            Request::RememberedNode { pos } => {
                let Some(block) = self.memory.block(block_pos_of(pos)).await? else {
                    return Ok(Value::Null);
                };
                let within = V3s16 {
                    x: pos.x.rem_euclid(16),
                    y: pos.y.rem_euclid(16),
                    z: pos.z.rem_euclid(16),
                };
                let metadata = block.metadata().find(|(p, _)| *p == within);
                Ok(json!({
                    "name": block.node_name(pos),
                    "metadata": metadata.map(|(_, m)| m),
                    "last_seen": block.last_seen,
                }))
            }
            Request::RememberedBlock { pos } => {
                let defs = client.session().node_defs();
                let block = self.memory.block(pos).await?;
                Ok(block.map_or(Value::Null, |block| {
                    let id_of = |name: &str| defs.and_then(|d| d.id_of(name));
                    json!({
                        "last_seen": block.last_seen,
                        "block": block.to_map_block(id_of),
                    })
                }))
            }
            Request::RememberedBlocks { region } => {
                let Region {
                    min,
                    max,
                    seen_since,
                } = region;
                let blocks = self.memory.blocks_in(min, max, seen_since).await?;
                Ok(blocks
                    .iter()
                    .map(|(pos, block)| json!({"pos": pos, "last_seen": block.last_seen}))
                    .collect())
            }
            Request::RememberedInventory { pos } => {
                let found = self.memory.inventory_at(pos).await?;
                Ok(found.map_or(Value::Null, |(inventory, last_seen)| {
                    json!({"inventory": inventory, "last_seen": last_seen})
                }))
            }
            Request::FindRememberedItems { name } => {
                let found = self.memory.find_items(&name).await?;
                Ok(found
                    .iter()
                    .map(|f| {
                        json!({"position": f.position, "count": f.count, "last_seen": f.last_seen})
                    })
                    .collect())
            }
            other => Err(Failure::Invalid(format!("{other:?} is not about memory"))),
        }
    }
}

/// The memory a request needs, if one was set up.
pub(crate) fn needed(memory: Option<&Remembering>) -> Result<&Remembering, Failure> {
    memory.ok_or_else(|| Failure::Invalid("no long-term memory was set up at login".into()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};

    use crate::testing::{Fake, StubAuth};
    use crate::worker::tests::{ask, event, joined, login};
    use crate::{Failure, Login, MemorySettings, Request, Worker};

    fn database(tag: &str) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ferris-luanti-bindings-{tag}-{nanos}.db"));
        format!("sqlite:{}", path.display())
    }

    fn remembering(server: &Fake, url: &str, save_changes_every: Option<f64>) -> Worker {
        let mut login = login(server);
        let mut memory = MemorySettings::new(url, "fake");
        memory.save_changes_every = save_changes_every;
        login.memory = Some(memory);
        Worker::login_with(login, || StubAuth).unwrap()
    }

    fn seen(server: &Fake, worker: &Worker) {
        server.floor();
        event(worker, |e| e.get("Moved").is_some());
    }

    fn at(x: i16, y: i16, z: i16) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    #[test]
    fn what_is_seen_is_remembered_and_read_back() {
        let server = Fake::start();
        let worker = remembering(&server, &database("read"), Some(0.0));
        seen(&server, &worker);
        let read = |request| ask(&worker, request).unwrap();
        read(json!("FlushMemory"));

        let node = read(json!({"RememberedNode": {"pos": at(3, 7, 3)}}));
        assert_eq!(node["name"], "unknown");
        assert!(node["last_seen"].as_u64().unwrap() > 0);
        let nowhere = read(json!({"RememberedNode": {"pos": at(300, 7, 3)}}));
        assert_eq!(nowhere, Value::Null);

        let region = json!({"min": at(-1, -1, -1), "max": at(1, 1, 1)});
        let blocks = read(json!({"RememberedBlocks": {"region": region}}));
        assert_eq!(blocks[0]["pos"], at(0, 0, 0));
        let block = read(json!({"RememberedBlock": {"pos": at(0, 0, 0)}}));
        assert!(block["block"].is_object() && block["last_seen"].is_u64());

        let chest = read(json!({"RememberedInventory": {"pos": at(1, 7, 3)}}));
        assert_eq!(chest["inventory"]["lists"][0]["name"], "main", "{chest}");
        let found = read(json!({"FindRememberedItems": {"name": "default:dirt"}}));
        assert_eq!(found[0]["position"], at(1, 7, 3));
        assert_eq!(found[0]["count"], 2);
    }

    #[test]
    fn leaving_saves_and_lets_the_database_go() {
        let url = database("leave");
        let server = Fake::start();
        let first = remembering(&server, &url, None);
        seen(&server, &first);
        // the block is not due for a while: leaving writes it
        let left = first.request(Request::Disconnect).unwrap();
        assert_eq!(left, json!({"unsent_chat": 0}));

        // the first client is not even dropped, yet the file is free
        let server = Fake::start();
        let second = remembering(&server, &url, None);
        let node = ask(&second, json!({"RememberedNode": {"pos": at(3, 7, 3)}}));
        assert_eq!(node.unwrap()["name"], "unknown");
    }

    #[test]
    fn a_way_is_found_by_what_is_remembered() {
        let url = database("path");
        let server = Fake::start();
        let worker = remembering(&server, &url, None);
        seen(&server, &worker);
        drop(worker);

        // this time the server sends none of the map
        let server = Fake::start();
        let worker = remembering(&server, &url, None);
        server.place_player();
        event(&worker, |e| e.get("Moved").is_some());
        let to = at(6, 8, 3);
        assert!(ask(&worker, json!({"FindPath": {"to": to.clone()}})).is_err());
        let region = json!({"min": at(-1, -1, -1), "max": at(1, 1, 1)});
        let way = ask(
            &worker,
            json!({"FindPath": {"to": to.clone(), "memory": region}}),
        );
        assert_eq!(way.unwrap().as_array().unwrap().last().unwrap(), &to);
    }

    #[test]
    fn without_a_memory_there_is_nothing_to_read() {
        let server = Fake::start();
        let worker = joined(&server);
        let refused = ask(&worker, json!("FlushMemory")).unwrap_err();
        assert!(matches!(refused, Failure::Invalid(_)), "{refused}");
    }

    #[test]
    fn a_database_that_cannot_be_opened_stops_the_login() {
        let server = Fake::start();
        let mut login = login(&server);
        login.memory = Some(MemorySettings::new("nonsense:x", "fake"));
        let failed = Worker::login_with(login, || StubAuth).unwrap_err();
        assert!(matches!(failed, Failure::Storage(_)), "{failed}");
    }

    #[test]
    fn memory_settings_are_read_and_their_address_is_not_shown() {
        let login: Login = serde_json::from_str(
            r#"{"server": "host:30000", "password": "pw", "config": {"player_name": "bot"},
                "memory": {"url": "postgres://bot:hunter2@db/world", "name": "home"}}"#,
        )
        .unwrap();
        let memory = login.memory.as_ref().unwrap();
        assert_eq!(memory.name, "home");
        assert_eq!(memory.save_changes_every, None);
        assert!(!format!("{login:?}").contains("hunter2"));
        let typo = serde_json::from_str::<MemorySettings>(r#"{"ulr": "x"}"#);
        assert!(typo.unwrap_err().to_string().contains("ulr"));
    }
}
