//! What Alibi keeps between runs: one SQLite file for the history and a folder of blobs
//! named by their SHA-256.

mod blobs;
mod history;
mod rows;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("file: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Store {
    conn: Connection,
    blobs: PathBuf,
    /// Blobs written by this process that no row names yet, so `prune` leaves them alone.
    pending: RefCell<HashSet<String>>,
}

const VERSION: i64 = 4;

const SCHEMA: &str = "
CREATE TABLE projects (id INTEGER PRIMARY KEY, path TEXT NOT NULL, name TEXT NOT NULL,
    created_at INTEGER NOT NULL);
CREATE TABLE agents (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, parent_id INTEGER,
    name TEXT NOT NULL, kind TEXT NOT NULL, model TEXT NOT NULL, is_local INTEGER NOT NULL,
    cwd TEXT NOT NULL, state TEXT NOT NULL, external_id TEXT, started_at INTEGER NOT NULL,
    ended_at INTEGER);
CREATE TABLE usage (agent_id INTEGER PRIMARY KEY, context_percent REAL, cost_usd REAL,
    five_hour_percent REAL, seven_day_percent REAL);
CREATE TABLE trees (cwd TEXT PRIMARY KEY, hash TEXT NOT NULL);
CREATE TABLE tasks (id INTEGER PRIMARY KEY, agent_id INTEGER NOT NULL, title TEXT NOT NULL,
    created_at INTEGER NOT NULL, finished_at INTEGER, reviewed_at INTEGER);
CREATE TABLE claims (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL, text TEXT NOT NULL,
    source TEXT NOT NULL);
CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim_id INTEGER NOT NULL, kind TEXT NOT NULL,
    level TEXT NOT NULL, passed INTEGER NOT NULL, tree_hash TEXT NOT NULL, summary TEXT NOT NULL,
    subject TEXT NOT NULL, blob TEXT, created_at INTEGER NOT NULL);
CREATE TABLE events (id INTEGER PRIMARY KEY, agent_id INTEGER NOT NULL, at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL, kind TEXT NOT NULL, tool TEXT NOT NULL, path TEXT,
    summary TEXT NOT NULL);
CREATE TABLE snapshots (event_id INTEGER NOT NULL, path TEXT NOT NULL, before TEXT,
    blob TEXT NOT NULL, PRIMARY KEY (event_id, path));
CREATE INDEX events_by_agent ON events (agent_id, at);
CREATE INDEX tasks_by_agent ON tasks (agent_id);
CREATE INDEX claims_by_task ON claims (task_id);
CREATE INDEX evidence_by_claim ON evidence (claim_id);
";

/// Plans and reports are only ever read whole, so they stay as JSON.
const PLANS: &str = "
CREATE TABLE plans (agent_id INTEGER PRIMARY KEY, steps TEXT NOT NULL);
CREATE TABLE reports (task_id INTEGER PRIMARY KEY, report TEXT NOT NULL);
";

/// Limits come back at a time, and the last word about them counts.
const RESETS: &str = "
ALTER TABLE usage ADD COLUMN five_hour_resets INTEGER;
ALTER TABLE usage ADD COLUMN seven_day_resets INTEGER;
ALTER TABLE usage ADD COLUMN at INTEGER;
";

/// Work that was sent back is not work that was accepted.
const OUTCOMES: &str = "ALTER TABLE tasks ADD COLUMN outcome TEXT;";

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let blobs = dir.join("blobs");
        std::fs::create_dir_all(&blobs)?;
        let conn = Connection::open(dir.join("alibi.db"))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "wal")?;
        conn.pragma_update(None, "synchronous", "normal")?;
        conn.pragma_update(None, "secure_delete", true)?;
        migrate(&conn)?;
        Ok(Self {
            conn,
            blobs,
            pending: RefCell::default(),
        })
    }
}

fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > VERSION {
        return Err(Error::Invalid(format!(
            "alibi.db was written by a newer Alibi (version {version})"
        )));
    }
    if version < 1 {
        conn.execute_batch(&format!(
            "BEGIN IMMEDIATE; {SCHEMA} PRAGMA user_version = 1; COMMIT;"
        ))?;
    }
    if version < 2 {
        conn.execute_batch(&format!(
            "BEGIN IMMEDIATE; {PLANS} PRAGMA user_version = 2; COMMIT;"
        ))?;
    }
    if version < 3 {
        conn.execute_batch(&format!(
            "BEGIN IMMEDIATE; {RESETS} PRAGMA user_version = 3; COMMIT;"
        ))?;
    }
    if version < 4 {
        conn.execute_batch(&format!(
            "BEGIN IMMEDIATE; {OUTCOMES} PRAGMA user_version = 4; COMMIT;"
        ))?;
    }
    Ok(())
}
