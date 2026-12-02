//! The long-term memory of a server, in SQLite or PostgreSQL.
//!
//! Every record belongs to a server, named by the program: two servers' worlds
//! never mix. A PostgreSQL database may be shared by several bots, which then
//! share all they know of a server. A SQLite file serves one bot at a time.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use ferris_luanti_proto::inventory::Inventory;
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::wire::{V3s16, WireError};
use ferris_luanti_session::hostility::{Hostility, Record, Subject, Verdict};
use ferris_luanti_session::mods::{Ingredient, Recipe};
use serde_json::{Value, json};
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqliteLockingMode, SqlitePool, SqlitePoolOptions};
use sqlx::{Executor, Row};

use crate::block::StoredBlock;

/// Why the memory could not be used.
#[derive(Debug)]
#[non_exhaustive]
pub enum StorageError {
    /// Another bot has the SQLite file open.
    InUse,
    /// The URL is neither `sqlite:` nor `postgres:`.
    UnknownUrl,
    /// The database failed.
    Database(sqlx::Error),
    /// A stored record could not be read.
    Corrupt(WireError),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("the SQLite file is in use by another bot"),
            Self::UnknownUrl => f.write_str("the URL is neither sqlite: nor postgres:"),
            Self::Database(e) => write!(f, "database error: {e}"),
            Self::Corrupt(e) => write!(f, "a stored record cannot be read: {e}"),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(e) => Some(e),
            Self::Corrupt(e) => Some(e),
            Self::InUse | Self::UnknownUrl => None,
        }
    }
}

impl From<sqlx::Error> for StorageError {
    fn from(e: sqlx::Error) -> Self {
        // SQLITE_BUSY and its extended codes
        let busy = e
            .as_database_error()
            .and_then(|d| d.code())
            .is_some_and(|c| matches!(c.as_ref(), "5" | "261" | "517"));
        if busy { Self::InUse } else { Self::Database(e) }
    }
}

impl From<WireError> for StorageError {
    fn from(e: WireError) -> Self {
        Self::Corrupt(e)
    }
}

enum Backend {
    Sqlite(SqlitePool),
    Postgres(PgPool),
}

/// Runs the same code on whichever database there is: the statements are
/// written to be understood by both.
macro_rules! on_pool {
    ($backend:expr, $pool:ident => $body:expr) => {
        match $backend {
            Backend::Sqlite($pool) => $body,
            Backend::Postgres($pool) => $body,
        }
    };
}

const BLOCKS_TABLE_SQLITE: &str = "CREATE TABLE IF NOT EXISTS blocks (
    server TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, z INTEGER NOT NULL,
    last_seen BIGINT NOT NULL, data BLOB NOT NULL, PRIMARY KEY (server, x, y, z))";

const BLOCKS_TABLE_POSTGRES: &str = "CREATE TABLE IF NOT EXISTS blocks (
    server TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, z INTEGER NOT NULL,
    last_seen BIGINT NOT NULL, data BYTEA NOT NULL, PRIMARY KEY (server, x, y, z))";

const INVENTORIES_TABLE: &str = "CREATE TABLE IF NOT EXISTS inventories (
    server TEXT NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, z INTEGER NOT NULL,
    last_seen BIGINT NOT NULL, data TEXT NOT NULL, PRIMARY KEY (server, x, y, z))";

const HOSTILITY_TABLE: &str = "CREATE TABLE IF NOT EXISTS hostility (
    server TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL,
    suspicion DOUBLE PRECISION NOT NULL, hits BIGINT NOT NULL, verdict TEXT,
    PRIMARY KEY (server, kind, name))";

const RECIPES_TABLE: &str = "CREATE TABLE IF NOT EXISTS recipes (
    server TEXT NOT NULL, item TEXT NOT NULL, last_seen BIGINT NOT NULL,
    data TEXT NOT NULL, PRIMARY KEY (server, item))";

/// The inventories in one block: its nodes are from its corner to 15 further.
const IN_BLOCK: &str = "server = $1 AND x BETWEEN $2 AND $2 + 15
    AND y BETWEEN $3 AND $3 + 15 AND z BETWEEN $4 AND $4 + 15";

/// An arbitrary number: the PostgreSQL lock under which tables are made.
const SCHEMA_LOCK: &str = "SELECT pg_advisory_xact_lock(7263341)";

/// The first node coordinate of the block at this block coordinate.
fn corner(block: i16) -> i32 {
    i32::from(block) * 16
}

/// Items found in a remembered inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundItems {
    /// The node whose inventory holds them.
    pub position: V3s16,
    /// How many, over all of its lists.
    pub count: u32,
    /// When the inventory was last seen, in Unix seconds.
    pub last_seen: u64,
}

fn node_position(row_x: i32, row_y: i32, row_z: i32) -> Result<V3s16, StorageError> {
    let c = |v: i32| i16::try_from(v).map_err(|_| StorageError::Corrupt(WireError::TooLarge));
    Ok(V3s16 {
        x: c(row_x)?,
        y: c(row_y)?,
        z: c(row_z)?,
    })
}

fn read_inventory(text: &str) -> Result<Inventory, StorageError> {
    serde_json::from_str(text).map_err(|_| StorageError::Corrupt(WireError::Decompress))
}

/// How a subject is stored: its kind and name.
fn key(subject: &Subject) -> (&'static str, &str) {
    match subject {
        Subject::Entity(name) => ("entity", name),
        Subject::Player(name) => ("player", name),
    }
}

/// Recipes as JSON: each an object of its parts, an ingredient being `null`,
/// `{"item": name}` or `{"group": name}`, with `"count": n` when a cell takes
/// more than one.
fn write_recipes(recipes: &[Recipe]) -> String {
    let ingredient = |cell: &Option<(Ingredient, u16)>| {
        let Some((ingredient, count)) = cell else {
            return Value::Null;
        };
        let mut value = match ingredient {
            Ingredient::Item(name) => json!({ "item": name }),
            Ingredient::Group(name) => json!({ "group": name }),
        };
        if *count != 1 {
            value["count"] = json!(count);
        }
        value
    };
    let recipes: Vec<Value> = recipes
        .iter()
        .map(|r| {
            json!({
                "method": r.method,
                "output": r.output.0,
                "count": r.output.1,
                "width": r.width,
                "ingredients": r.ingredients.iter().map(ingredient).collect::<Vec<_>>(),
            })
        })
        .collect();
    Value::from(recipes).to_string()
}

fn read_recipes(text: &str) -> Result<Vec<Recipe>, StorageError> {
    let corrupt = || StorageError::Corrupt(WireError::Decompress);
    let value: Value = serde_json::from_str(text).map_err(|_| corrupt())?;
    let string = |v: &Value| v.as_str().map(str::to_string);
    // an empty cell, or a cell with its count; `None` if it cannot be read
    let ingredient = |v: &Value| -> Option<Option<(Ingredient, u16)>> {
        let item = string(&v["item"]).map(Ingredient::Item);
        let Some(ingredient) = item.or_else(|| string(&v["group"]).map(Ingredient::Group)) else {
            return Some(None);
        };
        // one, unless it says
        let count = match &v["count"] {
            Value::Null => 1,
            count => u16::try_from(count.as_u64()?).ok()?,
        };
        Some(Some((ingredient, count)))
    };
    value
        .as_array()
        .ok_or_else(corrupt)?
        .iter()
        .map(|r| {
            Some(Recipe {
                method: string(&r["method"])?,
                output: (
                    string(&r["output"])?,
                    u16::try_from(r["count"].as_u64()?).ok()?,
                ),
                width: usize::try_from(r["width"].as_u64()?).ok()?,
                ingredients: r["ingredients"]
                    .as_array()?
                    .iter()
                    .map(ingredient)
                    .collect::<Option<_>>()?,
            })
        })
        .map(|r| r.ok_or_else(corrupt))
        .collect()
}

/// What is remembered of one server.
pub struct Memory {
    backend: Backend,
    server: String,
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

async fn open_sqlite(path: &str) -> Result<SqlitePool, StorageError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        // the lock taken by the first write is kept until the file is closed
        .locking_mode(SqliteLockingMode::Exclusive)
        .busy_timeout(Duration::from_millis(200));
    // one connection that is never replaced, so the lock is never let go
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    let made = async {
        let mut transaction = pool.begin().await?;
        transaction.execute(BLOCKS_TABLE_SQLITE).await?;
        transaction.execute(INVENTORIES_TABLE).await?;
        transaction.execute(HOSTILITY_TABLE).await?;
        transaction.execute(RECIPES_TABLE).await?;
        // a write even when the table was there, to take the lock now
        transaction.execute("PRAGMA user_version = 1").await?;
        transaction.commit().await
    };
    match made.await {
        Ok(()) => Ok(pool),
        Err(e) => {
            pool.close().await;
            Err(e.into())
        }
    }
}

async fn open_postgres(url: &str) -> Result<PgPool, StorageError> {
    let pool = PgPoolOptions::new().max_connections(4).connect(url).await?;
    // bots starting together would otherwise race to make the tables
    let mut transaction = pool.begin().await?;
    transaction.execute(SCHEMA_LOCK).await?;
    transaction.execute(BLOCKS_TABLE_POSTGRES).await?;
    transaction.execute(INVENTORIES_TABLE).await?;
    transaction.execute(HOSTILITY_TABLE).await?;
    transaction.execute(RECIPES_TABLE).await?;
    transaction.commit().await?;
    Ok(pool)
}

impl Memory {
    /// Opens the memory of the server called `server`, making the database's
    /// tables if need be. `url` is `sqlite:PATH`, for a file, or a
    /// `postgres://` URL.
    pub async fn open(url: &str, server: &str) -> Result<Self, StorageError> {
        let backend = if let Some(path) = url.strip_prefix("sqlite:") {
            Backend::Sqlite(open_sqlite(path).await?)
        } else if url.starts_with("postgres:") || url.starts_with("postgresql:") {
            Backend::Postgres(open_postgres(url).await?)
        } else {
            return Err(StorageError::UnknownUrl);
        };
        Ok(Self {
            backend,
            server: server.to_string(),
        })
    }

    /// Counts the transactions a SQLite memory commits from now on.
    #[cfg(test)]
    #[allow(clippy::unwrap_used, clippy::panic)]
    pub(crate) async fn count_commits(&self) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let Backend::Sqlite(pool) = &self.backend else {
            panic!("only SQLite commits can be counted");
        };
        let commits = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = commits.clone();
        // the pool's only connection, so the hook stays
        let mut connection = pool.acquire().await.unwrap();
        connection
            .lock_handle()
            .await
            .unwrap()
            .set_commit_hook(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                true
            });
        commits
    }

    /// Closes the database, letting go of a SQLite file.
    pub async fn close(self) {
        on_pool!(&self.backend, pool => pool.close().await);
    }

    /// Remembers blocks, by their position in blocks. One that is remembered
    /// as seen later than the new one is kept.
    pub async fn put_blocks(&self, blocks: &[(V3s16, StoredBlock)]) -> Result<(), StorageError> {
        on_pool!(&self.backend, pool => {
            let mut transaction = pool.begin().await?;
            for (pos, block) in blocks {
                let kept = sqlx::query(
                    "INSERT INTO blocks (server, x, y, z, last_seen, data)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (server, x, y, z) DO UPDATE
                     SET last_seen = excluded.last_seen, data = excluded.data
                     WHERE blocks.last_seen <= excluded.last_seen",
                )
                .bind(self.server.as_str())
                .bind(i32::from(pos.x))
                .bind(i32::from(pos.y))
                .bind(i32::from(pos.z))
                .bind(block.last_seen as i64)
                .bind(block.encode())
                .execute(&mut *transaction)
                .await?;
                // seen later already: what its inventories held then stands
                if kept.rows_affected() == 0 {
                    continue;
                }
                sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM inventories WHERE {IN_BLOCK}")))
                    .bind(self.server.as_str())
                    .bind(corner(pos.x))
                    .bind(corner(pos.y))
                    .bind(corner(pos.z))
                    .execute(&mut *transaction)
                    .await?;
                for (local, metadata) in block.metadata() {
                    if metadata.inventory.lists().is_empty() {
                        continue;
                    }
                    let text = serde_json::to_string(&metadata.inventory).unwrap_or_default();
                    sqlx::query(
                        "INSERT INTO inventories (server, x, y, z, last_seen, data)
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(self.server.as_str())
                    .bind(corner(pos.x) + i32::from(local.x))
                    .bind(corner(pos.y) + i32::from(local.y))
                    .bind(corner(pos.z) + i32::from(local.z))
                    .bind(block.last_seen as i64)
                    .bind(text)
                    .execute(&mut *transaction)
                    .await?;
                }
            }
            transaction.commit().await?;
        });
        Ok(())
    }

    /// Notes that blocks were seen at `seen` (Unix seconds), unchanged.
    pub async fn touch_blocks(&self, positions: &[V3s16], seen: u64) -> Result<(), StorageError> {
        on_pool!(&self.backend, pool => {
            let mut transaction = pool.begin().await?;
            for pos in positions {
                sqlx::query(
                    "UPDATE blocks SET last_seen = $5
                     WHERE server = $1 AND x = $2 AND y = $3 AND z = $4 AND last_seen < $5",
                )
                .bind(self.server.as_str())
                .bind(i32::from(pos.x))
                .bind(i32::from(pos.y))
                .bind(i32::from(pos.z))
                .bind(seen as i64)
                .execute(&mut *transaction)
                .await?;
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "UPDATE inventories SET last_seen = $5 WHERE {IN_BLOCK} AND last_seen < $5"
                )))
                .bind(self.server.as_str())
                .bind(corner(pos.x))
                .bind(corner(pos.y))
                .bind(corner(pos.z))
                .bind(seen as i64)
                .execute(&mut *transaction)
                .await?;
            }
            transaction.commit().await?;
        });
        Ok(())
    }

    /// The block remembered at `pos` (in blocks), if there is one.
    pub async fn block(&self, pos: V3s16) -> Result<Option<StoredBlock>, StorageError> {
        let found = self.blocks_in(pos, pos, 0).await?;
        Ok(found.into_iter().next().map(|(_, block)| block))
    }

    /// The remembered blocks from `min` to `max` (in blocks, both included)
    /// that were seen at `seen_since` (Unix seconds) or later.
    pub async fn blocks_in(
        &self,
        min: V3s16,
        max: V3s16,
        seen_since: u64,
    ) -> Result<Vec<(V3s16, StoredBlock)>, StorageError> {
        let mut found = Vec::new();
        on_pool!(&self.backend, pool => {
            let rows = sqlx::query(
                "SELECT x, y, z, last_seen, data FROM blocks
                 WHERE server = $1 AND x BETWEEN $2 AND $3 AND y BETWEEN $4 AND $5
                 AND z BETWEEN $6 AND $7 AND last_seen >= $8",
            )
            .bind(self.server.as_str())
            .bind(i32::from(min.x))
            .bind(i32::from(max.x))
            .bind(i32::from(min.y))
            .bind(i32::from(max.y))
            .bind(i32::from(min.z))
            .bind(i32::from(max.z))
            .bind(i64::try_from(seen_since).unwrap_or(i64::MAX))
            .fetch_all(pool)
            .await?;
            for row in rows {
                let coordinate = |name: &str| -> Result<i16, StorageError> {
                    let value: i32 = row.try_get(name)?;
                    Ok(i16::try_from(value).map_err(|_| WireError::TooLarge)?)
                };
                let pos = V3s16 {
                    x: coordinate("x")?,
                    y: coordinate("y")?,
                    z: coordinate("z")?,
                };
                let last_seen: i64 = row.try_get("last_seen")?;
                let data: Vec<u8> = row.try_get("data")?;
                found.push((pos, StoredBlock::decode(&data, last_seen.max(0) as u64)?));
            }
        });
        Ok(found)
    }

    /// The inventory remembered at the node `pos` (such as a chest's), and
    /// when it was last seen.
    pub async fn inventory_at(&self, pos: V3s16) -> Result<Option<(Inventory, u64)>, StorageError> {
        let found = on_pool!(&self.backend, pool => {
            let row = sqlx::query(
                "SELECT last_seen, data FROM inventories
                 WHERE server = $1 AND x = $2 AND y = $3 AND z = $4",
            )
            .bind(self.server.as_str())
            .bind(i32::from(pos.x))
            .bind(i32::from(pos.y))
            .bind(i32::from(pos.z))
            .fetch_optional(pool)
            .await?;
            match row {
                Some(row) => {
                    let seen: i64 = row.try_get("last_seen")?;
                    let data: String = row.try_get("data")?;
                    Some((read_inventory(&data)?, seen.max(0) as u64))
                }
                None => None,
            }
        });
        Ok(found)
    }

    /// Where the item called `name` was last seen to be, among the node
    /// inventories. This reads every remembered inventory of the server.
    pub async fn find_items(&self, name: &str) -> Result<Vec<FoundItems>, StorageError> {
        let mut found = Vec::new();
        on_pool!(&self.backend, pool => {
            let rows = sqlx::query(
                "SELECT x, y, z, last_seen, data FROM inventories WHERE server = $1
                 ORDER BY x, y, z",
            )
            .bind(self.server.as_str())
            .fetch_all(pool)
            .await?;
            for row in rows {
                let data: String = row.try_get("data")?;
                let count: u32 = read_inventory(&data)?
                    .lists()
                    .iter()
                    .flat_map(|list| &list.items)
                    .filter(|item| item.name == name && !item.is_empty())
                    .map(|item| u32::from(item.count))
                    .sum();
                if count > 0 {
                    let seen: i64 = row.try_get("last_seen")?;
                    found.push(FoundItems {
                        position: node_position(
                            row.try_get("x")?,
                            row.try_get("y")?,
                            row.try_get("z")?,
                        )?,
                        count,
                        last_seen: seen.max(0) as u64,
                    });
                }
            }
        });
        Ok(found)
    }

    /// Adds a hit's share of blame to a subject. Blame from several bots adds
    /// up.
    pub async fn add_blame(&self, subject: &Subject, share: f32) -> Result<(), StorageError> {
        let (kind, name) = key(subject);
        on_pool!(&self.backend, pool => {
            sqlx::query(
                "INSERT INTO hostility (server, kind, name, suspicion, hits, verdict)
                 VALUES ($1, $2, $3, $4, 1, NULL)
                 ON CONFLICT (server, kind, name) DO UPDATE
                 SET suspicion = hostility.suspicion + excluded.suspicion,
                     hits = hostility.hits + 1",
            )
            .bind(self.server.as_str())
            .bind(kind)
            .bind(name)
            .bind(f64::from(share))
            .execute(pool)
            .await?;
        });
        Ok(())
    }

    /// Remembers what the program says a subject is, or that it says nothing.
    pub async fn set_verdict(
        &self,
        subject: &Subject,
        verdict: Option<Verdict>,
    ) -> Result<(), StorageError> {
        let (kind, name) = key(subject);
        let verdict = verdict.map(|v| match v {
            Verdict::Hostile => "hostile",
            Verdict::Safe => "safe",
        });
        on_pool!(&self.backend, pool => {
            sqlx::query(
                "INSERT INTO hostility (server, kind, name, suspicion, hits, verdict)
                 VALUES ($1, $2, $3, 0, 0, $4)
                 ON CONFLICT (server, kind, name) DO UPDATE SET verdict = excluded.verdict",
            )
            .bind(self.server.as_str())
            .bind(kind)
            .bind(name)
            .bind(verdict)
            .execute(pool)
            .await?;
        });
        Ok(())
    }

    /// Drops everything remembered about a subject.
    pub async fn forget_subject(&self, subject: &Subject) -> Result<(), StorageError> {
        let (kind, name) = key(subject);
        on_pool!(&self.backend, pool => {
            sqlx::query("DELETE FROM hostility WHERE server = $1 AND kind = $2 AND name = $3")
                .bind(self.server.as_str())
                .bind(kind)
                .bind(name)
                .execute(pool)
                .await?;
        });
        Ok(())
    }

    /// Everything remembered about what attacks, in the order of the
    /// subjects, to [`restore`](ferris_luanti_session::hostility::Hostility::restore).
    pub async fn hostility(&self) -> Result<Vec<(Subject, Record)>, StorageError> {
        let mut found = Vec::new();
        on_pool!(&self.backend, pool => {
            let rows = sqlx::query(
                "SELECT kind, name, suspicion, hits, verdict FROM hostility WHERE server = $1",
            )
            .bind(self.server.as_str())
            .fetch_all(pool)
            .await?;
            for row in rows {
                let kind: String = row.try_get("kind")?;
                let name: String = row.try_get("name")?;
                let suspicion: f64 = row.try_get("suspicion")?;
                let hits: i64 = row.try_get("hits")?;
                let verdict: Option<String> = row.try_get("verdict")?;
                let subject = if kind == "player" {
                    Subject::Player(name)
                } else {
                    Subject::Entity(name)
                };
                let record = Record {
                    suspicion: suspicion as f32,
                    hits: u32::try_from(hits).unwrap_or(u32::MAX),
                    verdict: verdict.and_then(|v| match v.as_str() {
                        "hostile" => Some(Verdict::Hostile),
                        "safe" => Some(Verdict::Safe),
                        _ => None,
                    }),
                };
                found.push((subject, record));
            }
        });
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    /// Puts everything remembered about what attacks into `hostility`, such
    /// as a client's, replacing what it knows of the same subjects.
    pub async fn restore_hostility(&self, hostility: &mut Hostility) -> Result<(), StorageError> {
        for (subject, record) in self.hostility().await? {
            hostility.restore(subject, record);
        }
        Ok(())
    }

    /// The remembered blocks from `min` to `max` (in blocks) seen at
    /// `seen_since` or later, as map blocks with the ids `id_of` gives their
    /// node names now: what a session's `find_path_with` goes by. For
    /// example, `id_of` can be
    /// `|name| session.node_defs().and_then(|d| d.id_of(name))`.
    pub async fn map_in(
        &self,
        min: V3s16,
        max: V3s16,
        seen_since: u64,
        id_of: impl Fn(&str) -> Option<u16>,
    ) -> Result<HashMap<V3s16, MapBlock>, StorageError> {
        let blocks = self.blocks_in(min, max, seen_since).await?;
        Ok(blocks
            .into_iter()
            .map(|(pos, block)| (pos, block.to_map_block(&id_of)))
            .collect())
    }

    /// Remembers all the ways to make `item`, as seen at `seen` (Unix
    /// seconds); none is worth knowing too. A later look is kept over an
    /// earlier one.
    pub async fn put_recipes(
        &self,
        item: &str,
        recipes: &[Recipe],
        seen: u64,
    ) -> Result<(), StorageError> {
        on_pool!(&self.backend, pool => {
            sqlx::query(
                "INSERT INTO recipes (server, item, last_seen, data) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (server, item) DO UPDATE
                 SET last_seen = excluded.last_seen, data = excluded.data
                 WHERE recipes.last_seen <= excluded.last_seen",
            )
            .bind(self.server.as_str())
            .bind(item)
            .bind(seen as i64)
            .bind(write_recipes(recipes))
            .execute(pool)
            .await?;
        });
        Ok(())
    }

    /// The remembered ways to make `item` and when they were read: `None` if
    /// they never were, an empty list if there are none.
    pub async fn recipes(&self, item: &str) -> Result<Option<(Vec<Recipe>, u64)>, StorageError> {
        let found = on_pool!(&self.backend, pool => {
            let row = sqlx::query(
                "SELECT last_seen, data FROM recipes WHERE server = $1 AND item = $2",
            )
            .bind(self.server.as_str())
            .bind(item)
            .fetch_optional(pool)
            .await?;
            match row {
                Some(row) => {
                    let seen: i64 = row.try_get("last_seen")?;
                    let data: String = row.try_get("data")?;
                    Some((read_recipes(&data)?, seen.max(0) as u64))
                }
                None => None,
            }
        });
        Ok(found)
    }

    /// The items whose recipes are remembered, in order of name.
    pub async fn known_recipes(&self) -> Result<Vec<String>, StorageError> {
        let mut found = Vec::new();
        on_pool!(&self.backend, pool => {
            let rows = sqlx::query("SELECT item FROM recipes WHERE server = $1")
                .bind(self.server.as_str())
                .fetch_all(pool)
                .await?;
            for row in rows {
                found.push(row.try_get::<String, _>("item")?);
            }
        });
        // sorted here: the databases order text differently
        found.sort();
        Ok(found)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn recipes_stored_before_cells_had_counts_take_one_of_each() {
        let old = r#"[{"method":"Crafting","output":"default:stick","count":4,"width":1,
            "ingredients":[{"item":"default:wood"},null,{"group":"wood"}]}]"#;
        let read = read_recipes(old).unwrap();
        assert_eq!(
            read[0].ingredients,
            vec![
                Some((Ingredient::Item("default:wood".into()), 1)),
                None,
                Some((Ingredient::Group("wood".into()), 1)),
            ]
        );
    }

    #[test]
    fn a_count_that_is_not_a_stack_size_is_corrupt() {
        let bad = r#"[{"method":"Crafting","output":"a:b","count":1,"width":1,
            "ingredients":[{"item":"a:c","count":70000}]}]"#;
        assert!(read_recipes(bad).is_err());
    }
}
