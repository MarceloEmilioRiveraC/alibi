//! File copies over time, and forgetting.

use std::collections::btree_map::{BTreeMap, Entry};
use std::collections::{HashMap, HashSet};
use std::fs;

use alibi_core::{AgentState, Id, Millis, now};
use rusqlite::params;

use crate::blobs::is_hash;
use crate::{Result, Store};

struct Old {
    id: Id,
    parent: Option<Id>,
    ended: Option<Millis>,
}

impl Store {
    /// Remembers a file an edit changed. `before` is `None` when it did not exist.
    pub fn add_snapshot(
        &self,
        event_id: Id,
        path: &str,
        before: Option<&str>,
        blob: &str,
    ) -> Result<()> {
        for blob in before.into_iter().chain([blob]) {
            self.blob_path(blob)?;
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO snapshots VALUES (?1, ?2, ?3, ?4)",
            params![event_id, path, before, blob],
        )?;
        let mut pending = self.pending.borrow_mut();
        before.into_iter().chain([blob]).for_each(|blob| {
            pending.remove(blob);
        });
        Ok(())
    }

    /// What the agent changed between two moments, by path: the content before its first edit
    /// and after its last one.
    pub fn changed(
        &self,
        agent_id: Id,
        from: Millis,
        to: Millis,
    ) -> Result<Vec<(String, Option<String>, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT s.path, s.before, s.blob FROM snapshots s JOIN events e ON e.id = s.event_id
             WHERE e.agent_id = ?1 AND e.at BETWEEN ?2 AND ?3 ORDER BY e.at, e.id",
        )?;
        let mut rows = statement.query(params![agent_id, from, to])?;
        let mut files: BTreeMap<String, (Option<String>, String)> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let after: String = row.get(2)?;
            match files.entry(row.get(0)?) {
                Entry::Occupied(mut seen) => seen.get_mut().1 = after,
                Entry::Vacant(new) => {
                    new.insert((row.get(1)?, after));
                }
            }
        }
        Ok(files
            .into_iter()
            .filter(|(_, (before, after))| before.as_ref() != Some(after))
            .map(|(path, (before, after))| (path, before, after))
            .collect())
    }

    /// A recording is only to look at the result: it goes some time after the work is accepted, so
    /// that an accept can be taken back, or after a week.
    pub fn forget_recordings(&self) -> Result<()> {
        let over = "kind = 'recording' AND blob IS NOT NULL
             AND (created_at < ?1 OR claim_id IN (SELECT c.id FROM claims c
                  JOIN tasks t ON t.id = c.task_id WHERE t.reviewed_at < ?2))";
        let (week, hour) = (now() - 7 * 86_400_000, now() - 3_600_000);
        let mut statement = self
            .conn
            .prepare(&format!("SELECT DISTINCT blob FROM evidence WHERE {over}"))?;
        let blobs: Vec<String> = statement
            .query_map(params![week, hour], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        if blobs.is_empty() {
            return Ok(());
        }
        self.conn.execute(
            &format!("UPDATE evidence SET blob = NULL WHERE {over}"),
            params![week, hour],
        )?;
        let refs = self.blob_refs()?;
        for blob in blobs.iter().filter(|b| !refs.contains_key(*b)) {
            fs::remove_file(self.blob_path(blob)?)?;
        }
        Ok(())
    }

    /// Forgets agents that ended before `older_than`, then the oldest finished ones until
    /// everything fits in `max_bytes`. A live agent and its parents are never removed.
    pub fn prune(&self, older_than: Millis, max_bytes: u64) -> Result<()> {
        self.forget_recordings()?;
        let mut agents = self.all_agents()?;
        let mut refs = self.blob_refs()?;
        let mut sizes = HashMap::new();
        for entry in fs::read_dir(&self.blobs)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_hash(&name) {
                continue;
            }
            if refs.contains_key(&name) || self.pending.borrow().contains(&name) {
                sizes.insert(name, entry.metadata()?.len());
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        let mut blob_bytes: u64 = sizes.values().sum();

        loop {
            // Only an agent without children may go, so the tree never loses a parent.
            let parents: HashSet<Id> = agents.iter().filter_map(|a| a.parent).collect();
            let next = agents
                .iter()
                .enumerate()
                .filter(|(_, a)| !parents.contains(&a.id))
                .filter_map(|(i, a)| a.ended.map(|ended| (ended, a.id, i)))
                .min();
            let Some((ended, id, index)) = next else {
                break;
            };
            if ended >= older_than && self.database_bytes()? + blob_bytes <= max_bytes {
                break;
            }
            for blob in self.forget(id)? {
                let Some(count) = refs.get_mut(&blob) else {
                    continue;
                };
                *count -= 1;
                if *count == 0 && !self.pending.borrow().contains(&blob) {
                    refs.remove(&blob);
                    if let Some(size) = sizes.remove(&blob) {
                        fs::remove_file(self.blob_path(&blob)?)?;
                        blob_bytes -= size;
                    }
                }
            }
            agents.swap_remove(index);
        }
        self.conn.execute_batch(
            "DELETE FROM trees WHERE cwd NOT IN (SELECT cwd FROM agents);
             VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        Ok(())
    }

    /// Removes everything Alibi saved. The folder and an empty database stay.
    pub fn wipe(&self) -> Result<()> {
        self.conn.execute_batch(
            "BEGIN;
             DELETE FROM projects; DELETE FROM agents; DELETE FROM usage; DELETE FROM trees;
             DELETE FROM tasks; DELETE FROM claims; DELETE FROM evidence; DELETE FROM events;
             DELETE FROM snapshots; DELETE FROM plans; DELETE FROM reports;
             COMMIT; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        self.pending.borrow_mut().clear();
        for entry in fs::read_dir(&self.blobs)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // Only files with names Alibi gives, in case something else was put here.
            if is_hash(&name) || name.starts_with(".tmp-") {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    fn all_agents(&self) -> Result<Vec<Old>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, parent_id, state, ended_at, started_at FROM agents")?;
        let agents = statement
            .query_map([], |r| {
                let state = AgentState::parse(&r.get::<_, String>(2)?);
                let ended: Option<Millis> = r.get(3)?;
                let started: Millis = r.get(4)?;
                Ok(Old {
                    id: r.get(0)?,
                    parent: r.get(1)?,
                    ended: state
                        .filter(|s| !s.is_live())
                        .map(|_| ended.unwrap_or(started)),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(agents)
    }

    fn blob_refs(&self) -> Result<HashMap<String, usize>> {
        let mut statement = self.conn.prepare(
            "SELECT blob FROM snapshots
             UNION ALL SELECT before FROM snapshots WHERE before IS NOT NULL
             UNION ALL SELECT blob FROM evidence WHERE blob IS NOT NULL",
        )?;
        let mut refs = HashMap::new();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            *refs.entry(row.get::<_, String>(0)?).or_insert(0) += 1;
        }
        Ok(refs)
    }

    /// Pages in use, so space freed but not yet returned does not count.
    fn database_bytes(&self) -> Result<u64> {
        let bytes: i64 = self.conn.query_row(
            "SELECT (page_count - freelist_count) * page_size
             FROM pragma_page_count, pragma_freelist_count, pragma_page_size",
            [],
            |r| r.get(0),
        )?;
        Ok(bytes.max(0) as u64)
    }

    /// Deletes one agent and all that hangs from it; returns the blob references it held.
    fn forget(&self, agent: Id) -> Result<Vec<String>> {
        const EVENTS: &str = "SELECT id FROM events WHERE agent_id = ?1";
        const CLAIMS: &str =
            "SELECT id FROM claims WHERE task_id IN (SELECT id FROM tasks WHERE agent_id = ?1)";
        let tx = self.conn.unchecked_transaction()?;
        let blobs = tx
            .prepare(&format!(
                "SELECT blob FROM snapshots WHERE event_id IN ({EVENTS})
                 UNION ALL SELECT before FROM snapshots
                 WHERE before IS NOT NULL AND event_id IN ({EVENTS})
                 UNION ALL SELECT blob FROM evidence
                 WHERE blob IS NOT NULL AND claim_id IN ({CLAIMS})"
            ))?
            .query_map([agent], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for sql in [
            format!("DELETE FROM snapshots WHERE event_id IN ({EVENTS})"),
            format!("DELETE FROM evidence WHERE claim_id IN ({CLAIMS})"),
            format!("DELETE FROM claims WHERE id IN ({CLAIMS})"),
            "DELETE FROM reports WHERE task_id IN (SELECT id FROM tasks WHERE agent_id = ?1)"
                .into(),
            "DELETE FROM plans WHERE agent_id = ?1".into(),
            "DELETE FROM tasks WHERE agent_id = ?1".into(),
            "DELETE FROM events WHERE agent_id = ?1".into(),
            "DELETE FROM usage WHERE agent_id = ?1".into(),
            "DELETE FROM agents WHERE id = ?1".into(),
        ] {
            tx.execute(&sql, [agent])?;
        }
        tx.commit()?;
        Ok(blobs)
    }
}
