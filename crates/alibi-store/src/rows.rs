//! Writing changes and reading them back.

use std::collections::HashSet;
use std::sync::Arc;

use alibi_core::*;
use rusqlite::{Connection, Params, Row, params};

use crate::{Error, Result, Store};

impl Store {
    /// Saves one change. Repeating it is harmless.
    pub fn record(&self, change: &Change) -> Result<()> {
        self.record_all(std::slice::from_ref(change))
    }

    /// Saves all of them or none.
    pub fn record_all(&self, changes: &[Change]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for change in changes {
            write(&tx, change)?;
        }
        tx.commit()?;
        let mut pending = self.pending.borrow_mut();
        for change in changes {
            if let Change::Evidence(Evidence { blob: Some(b), .. }) = change {
                pending.remove(b);
            }
        }
        Ok(())
    }

    /// The changes that rebuild a `World`. Meant for startup: an agent still marked live
    /// belongs to an earlier run, so it is closed first.
    pub fn load(&self) -> Result<Vec<Change>> {
        self.close_leftovers()?;
        let mut out = Vec::new();
        self.read(
            "SELECT id, path, name, created_at FROM projects ORDER BY id",
            &mut out,
            |r| {
                Ok(Some(Change::Project(Project {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                    created_at: r.get(3)?,
                })))
            },
        )?;
        self.read(
            "SELECT id, project_id, parent_id, name, kind, model, is_local, cwd, state,
                    external_id, started_at, ended_at FROM agents ORDER BY id",
            &mut out,
            |r| {
                let Some(state) = AgentState::parse(&r.get::<_, String>(8)?) else {
                    return Ok(None);
                };
                Ok(Some(Change::Agent(Agent {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    name: r.get(3)?,
                    kind: r.get(4)?,
                    model: r.get(5)?,
                    is_local: r.get(6)?,
                    cwd: r.get(7)?,
                    state,
                    external_id: r.get(9)?,
                    started_at: r.get(10)?,
                    ended_at: r.get(11)?,
                })))
            },
        )?;
        self.read("SELECT cwd, hash FROM trees", &mut out, |r| {
            Ok(Some(Change::Tree {
                cwd: r.get(0)?,
                hash: r.get(1)?,
            }))
        })?;
        self.read(
            "SELECT id, agent_id, title, created_at, finished_at, reviewed_at, outcome
             FROM tasks
             ORDER BY id",
            &mut out,
            |r| {
                Ok(Some(Change::Task(Task {
                    id: r.get(0)?,
                    agent_id: r.get(1)?,
                    title: r.get(2)?,
                    created_at: r.get(3)?,
                    finished_at: r.get(4)?,
                    reviewed_at: r.get(5)?,
                    outcome: (r.get::<_, Option<String>>(6)?).and_then(|o| Outcome::parse(&o)),
                })))
            },
        )?;
        self.read("SELECT agent_id, steps FROM plans", &mut out, |r| {
            let steps = serde_json::from_str(&r.get::<_, String>(1)?);
            let agent_id = r.get(0)?;
            Ok(steps.ok().map(|steps| Change::Plan { agent_id, steps }))
        })?;
        self.read("SELECT report FROM reports", &mut out, |r| {
            let report = serde_json::from_str(&r.get::<_, String>(0)?);
            Ok(report.ok().map(Change::Report))
        })?;
        self.read(
            "SELECT id, task_id, text, source FROM claims ORDER BY id",
            &mut out,
            |r| {
                let Some(source) = ClaimSource::parse(&r.get::<_, String>(3)?) else {
                    return Ok(None);
                };
                Ok(Some(Change::Claim(Claim {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    text: r.get(2)?,
                    source,
                })))
            },
        )?;
        self.read(
            "SELECT id, claim_id, kind, level, passed, tree_hash, summary, subject, blob,
                    created_at FROM evidence ORDER BY id",
            &mut out,
            |r| {
                let (Some(kind), Some(level)) = (
                    EvidenceKind::parse(&r.get::<_, String>(2)?),
                    Level::parse(&r.get::<_, String>(3)?),
                ) else {
                    return Ok(None);
                };
                Ok(Some(Change::Evidence(Evidence {
                    id: r.get(0)?,
                    claim_id: r.get(1)?,
                    kind,
                    level,
                    passed: r.get(4)?,
                    tree_hash: r.get(5)?,
                    summary: r.get(6)?,
                    subject: r.get(7)?,
                    blob: r.get(8)?,
                    created_at: r.get(9)?,
                })))
            },
        )?;
        self.read_past(&mut out)?;
        self.read(
            "SELECT agent_id, context_percent, cost_usd, five_hour_percent, seven_day_percent,
                    five_hour_resets, seven_day_resets, at FROM usage",
            &mut out,
            |r| {
                Ok(Some(Change::Usage {
                    agent_id: r.get(0)?,
                    usage: Usage {
                        context_percent: r.get(1)?,
                        cost_usd: r.get(2)?,
                        five_hour_percent: r.get(3)?,
                        seven_day_percent: r.get(4)?,
                        five_hour_resets: r.get(5)?,
                        seven_day_resets: r.get(6)?,
                        at: r.get(7)?,
                    },
                }))
            },
        )?;
        Ok(out)
    }

    fn close_leftovers(&self) -> Result<()> {
        for state in AgentState::ALL.iter().filter(|s| s.is_live()) {
            self.conn.execute(
                "UPDATE agents SET state = ?1, ended_at = COALESCE(
                     (SELECT MAX(at) FROM events WHERE agent_id = agents.id), started_at)
                 WHERE state = ?2",
                [AgentState::Closed.as_str(), state.as_str()],
            )?;
        }
        Ok(())
    }

    /// What each agent did, in one piece. A name that comes again and again is kept once.
    fn read_past(&self, out: &mut Vec<Change>) -> Result<()> {
        let mut statement = self.conn.prepare(
            "SELECT id, agent_id, at, duration_ms, kind, tool, path, summary FROM events
             ORDER BY agent_id, at, id",
        )?;
        let mut rows = statement.query([])?;
        let mut names: HashSet<Arc<str>> = HashSet::new();
        let mut once = |name: &str| match names.get(name) {
            Some(known) => known.clone(),
            None => {
                let new: Arc<str> = name.into();
                names.insert(new.clone());
                new
            }
        };
        let mut read = |r: &Row| -> rusqlite::Result<Option<Event>> {
            let Some(kind) = EventKind::parse(r.get_ref(4)?.as_str()?) else {
                return Ok(None);
            };
            Ok(Some(Event {
                id: r.get(0)?,
                agent_id: r.get(1)?,
                at: r.get(2)?,
                duration_ms: r.get(3)?,
                kind,
                tool: once(r.get_ref(5)?.as_str()?),
                path: r.get_ref(6)?.as_str_or_null()?.map(&mut once),
                summary: r.get_ref(7)?.as_str()?.into(),
            }))
        };
        let mut events: Vec<Event> = Vec::new();
        let mut close = |events: &mut Vec<Event>| {
            if let Some(agent_id) = events.first().map(|e| e.agent_id) {
                let mut events = std::mem::take(events);
                events.shrink_to_fit();
                out.push(Change::Past { agent_id, events });
            }
        };
        while let Some(row) = rows.next()? {
            let Ok(Some(event)) = read(row) else { continue };
            if events.first().is_some_and(|e| e.agent_id != event.agent_id) {
                close(&mut events);
            }
            events.push(event);
        }
        close(&mut events);
        Ok(())
    }

    /// A row that cannot be understood is skipped; a database error is not.
    fn read(
        &self,
        sql: &str,
        out: &mut Vec<Change>,
        map: impl Fn(&Row) -> rusqlite::Result<Option<Change>>,
    ) -> Result<()> {
        let mut statement = self.conn.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Ok(Some(change)) = map(row) {
                out.push(change);
            }
        }
        Ok(())
    }
}

fn run(conn: &Connection, sql: &str, values: impl Params) -> Result<()> {
    conn.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

fn json(value: &impl serde::Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|e| Error::Invalid(e.to_string()))
}

fn write(c: &Connection, change: &Change) -> Result<()> {
    match change {
        Change::Project(p) => run(
            c,
            "INSERT OR REPLACE INTO projects VALUES (?1, ?2, ?3, ?4)",
            params![p.id, p.path, p.name, p.created_at],
        ),
        Change::Agent(a) => run(
            c,
            "INSERT OR REPLACE INTO agents
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                a.id,
                a.project_id,
                a.parent_id,
                a.name,
                a.kind,
                a.model,
                a.is_local,
                a.cwd,
                a.state.as_str(),
                a.external_id,
                a.started_at,
                a.ended_at
            ],
        ),
        Change::AgentState {
            agent_id,
            state,
            at,
        } => run(
            c,
            "UPDATE agents SET state = ?2, ended_at = ?3 WHERE id = ?1",
            params![agent_id, state.as_str(), (!state.is_live()).then_some(*at)],
        ),
        Change::Task(t) => run(
            c,
            "INSERT OR REPLACE INTO tasks VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                t.id,
                t.agent_id,
                t.title,
                t.created_at,
                t.finished_at,
                t.reviewed_at,
                t.outcome.map(Outcome::as_str)
            ],
        ),
        Change::Plan { agent_id, steps } => run(
            c,
            "INSERT OR REPLACE INTO plans VALUES (?1, ?2)",
            params![agent_id, json(steps)?],
        ),
        Change::Report(r) => run(
            c,
            "INSERT OR REPLACE INTO reports VALUES (?1, ?2)",
            params![r.task_id, json(r)?],
        ),
        Change::Claim(k) => run(
            c,
            "INSERT OR REPLACE INTO claims VALUES (?1, ?2, ?3, ?4)",
            params![k.id, k.task_id, k.text, k.source.as_str()],
        ),
        Change::Evidence(e) => run(
            c,
            "INSERT OR REPLACE INTO evidence VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                e.id,
                e.claim_id,
                e.kind.as_str(),
                e.level.as_str(),
                e.passed,
                e.tree_hash,
                e.summary,
                e.subject,
                e.blob,
                e.created_at
            ],
        ),
        Change::Event(e) => run(
            c,
            "INSERT OR REPLACE INTO events VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                e.id,
                e.agent_id,
                e.at,
                e.duration_ms,
                e.kind.as_str(),
                e.tool,
                e.path,
                e.summary
            ],
        ),
        Change::Usage { agent_id, usage: u } => run(
            c,
            "INSERT OR REPLACE INTO usage VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                agent_id,
                u.context_percent,
                u.cost_usd,
                u.five_hour_percent,
                u.seven_day_percent,
                u.five_hour_resets,
                u.seven_day_resets,
                u.at
            ],
        ),
        Change::Tree { cwd, hash } => run(
            c,
            "INSERT OR REPLACE INTO trees VALUES (?1, ?2)",
            [cwd, hash],
        ),
        // A question and a server only mean something while the program runs, and the past was
        // read from here.
        Change::Waiting { .. } | Change::Server(_) | Change::Past { .. } => Ok(()),
    }
}
