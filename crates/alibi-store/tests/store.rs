use alibi_core::*;
use alibi_store::Store;

fn agent(id: Id, parent: Option<Id>, state: AgentState) -> Agent {
    Agent {
        id,
        project_id: 1,
        parent_id: parent,
        name: format!("agent {id}"),
        kind: "claude".into(),
        model: "opus".into(),
        is_local: false,
        cwd: "C:/work".into(),
        state,
        external_id: Some("abc".into()),
        started_at: 10,
        ended_at: (!state.is_live()).then_some(20),
    }
}

/// One agent with a task, a claim, proof with a blob, and an event.
fn history(store: &Store, id: Id, state: AgentState, output: &[u8]) -> Vec<Change> {
    let blob = store.put_blob(output).unwrap();
    let changes = vec![
        Change::Agent(agent(id, None, state)),
        Change::Task(Task {
            id: id + 1,
            agent_id: id,
            title: "fix it".into(),
            created_at: 11,
            finished_at: Some(19),
            reviewed_at: None,
            outcome: None,
        }),
        Change::Plan {
            agent_id: id,
            steps: vec![Step {
                key: "1".into(),
                text: "Read it".into(),
                state: StepState::Done,
                started_at: Some(11),
                ended_at: Some(12),
            }],
        },
        Change::Report(Report {
            task_id: id + 1,
            done: vec!["Fixed".into()],
            question: Some(Choice {
                text: "Ship it?".into(),
                ..Choice::default()
            }),
            ..Report::default()
        }),
        Change::Claim(Claim {
            id: id + 2,
            task_id: id + 1,
            text: "Tests pass".into(),
            source: ClaimSource::Alibi,
        }),
        Change::Evidence(Evidence {
            id: id + 3,
            claim_id: id + 2,
            kind: EvidenceKind::Command,
            level: Level::Observed,
            passed: true,
            tree_hash: "tree".into(),
            summary: "cargo test: 3 passed".into(),
            subject: "cargo test".into(),
            blob: Some(blob),
            created_at: 12,
        }),
        Change::Event(Event {
            id: id + 4,
            agent_id: id,
            at: 15,
            duration_ms: 3,
            kind: EventKind::Run,
            tool: "Bash".into(),
            path: None,
            summary: "cargo test".into(),
        }),
    ];
    store.record_all(&changes).unwrap();
    changes
}

#[test]
fn what_was_recorded_rebuilds_the_same_world() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let changes = history(&store, 100, AgentState::Working, b"ok");
    let usage = Usage {
        context_percent: Some(40.5),
        cost_usd: Some(1.25),
        five_hour_percent: Some(12.),
        five_hour_resets: Some(9_000),
        at: Some(8_000),
        ..Usage::default()
    };
    store
        .record_all(&[
            Change::Tree {
                cwd: "C:/work".into(),
                hash: "tree".into(),
            },
            Change::Usage {
                agent_id: 100,
                usage,
            },
        ])
        .unwrap();
    // Recording again changes nothing.
    store.record_all(&changes).unwrap();
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    let mut world = World::default();
    for change in store.load().unwrap() {
        world.apply(change);
    }
    let back = &world.agents[&100];
    assert_eq!(back.state, AgentState::Closed, "it was live at exit");
    assert_eq!(back.ended_at, Some(15));
    assert_eq!(back.external_id.as_deref(), Some("abc"));
    assert_eq!(world.usage(100), usage);
    assert_eq!(world.events(100).len(), 1);
    assert_eq!(world.evidence(102).len(), 1);
    assert_eq!(world.verdict(&world.tasks[&101]), Verdict::Proven);
}

#[test]
fn a_row_from_the_future_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    history(&store, 100, AgentState::Done, b"ok");
    rusqlite::Connection::open(dir.path().join("alibi.db"))
        .unwrap()
        .execute("UPDATE evidence SET level = 'notarised'", [])
        .unwrap();
    let changes = store.load().unwrap();
    assert!(!changes.iter().any(|c| matches!(c, Change::Evidence(_))));
    assert!(changes.iter().any(|c| matches!(c, Change::Claim(_))));
}

#[test]
fn blobs_are_kept_once_and_only_by_hash() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let a = store.put_blob(b"same").unwrap();
    assert_eq!(store.put_blob(b"same").unwrap(), a);
    assert_eq!(
        std::fs::read_dir(dir.path().join("blobs")).unwrap().count(),
        1
    );
    assert_eq!(store.blob(&a).unwrap(), b"same");
    for bad in ["../alibi.db", "abc", &"g".repeat(64), &"A".repeat(64)] {
        let error = store.blob(bad).unwrap_err().to_string();
        assert_eq!(error, "not a blob name", "{bad}");
    }
}

#[test]
fn a_stretch_of_time_shows_only_what_the_agent_changed_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let blobs: Vec<_> = (0..4u8).map(|n| store.put_blob(&[n]).unwrap()).collect();
    // Between 20 and 30 somebody else turned `a` from 2 into 3.
    let edits = [
        (1, 10, "a", Some(0), 1),
        (2, 20, "a", Some(1), 2),
        (3, 30, "a", Some(3), 0),
        (4, 30, "b", None, 1),
    ];
    for (id, at, path, before, after) in edits {
        store
            .record(&Change::Event(Event {
                id,
                agent_id: 7,
                at,
                duration_ms: 0,
                kind: EventKind::Edit,
                tool: "Edit".into(),
                path: Some(path.into()),
                summary: "".into(),
            }))
            .unwrap();
        let before = before.map(|i: usize| blobs[i].as_str());
        store.add_snapshot(id, path, before, &blobs[after]).unwrap();
    }
    let row = |path: &str, before: Option<usize>, after: usize| {
        (
            path.into(),
            before.map(|i| blobs[i].clone()),
            blobs[after].clone(),
        )
    };
    assert_eq!(store.changed(7, 5, 25).unwrap(), [row("a", Some(0), 2)]);
    assert_eq!(
        store.changed(7, 26, 40).unwrap(),
        [row("a", Some(3), 0), row("b", None, 1)]
    );
    assert!(store.changed(8, 0, 40).unwrap().is_empty());
}

#[test]
fn prune_forgets_old_finished_work_and_wipe_forgets_all() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    history(&store, 100, AgentState::Done, b"old output");
    history(&store, 200, AgentState::Working, b"live output");
    // An old parent of a live agent stays.
    store
        .record_all(&[
            Change::Agent(agent(300, None, AgentState::Done)),
            Change::Agent(agent(301, Some(300), AgentState::Working)),
        ])
        .unwrap();
    let loose = store.put_blob(b"not named yet").unwrap();
    let agents = |store: &Store| {
        let mut ids: Vec<Id> = Vec::new();
        let db = rusqlite::Connection::open(dir.path().join("alibi.db")).unwrap();
        let mut statement = db.prepare("SELECT id FROM agents ORDER BY id").unwrap();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            ids.push(row.get(0).unwrap());
        }
        let _ = store;
        ids
    };
    let blobs = || std::fs::read_dir(dir.path().join("blobs")).unwrap().count();

    store.prune(5, u64::MAX).unwrap();
    assert_eq!(agents(&store), [100, 200, 300, 301], "nothing is that old");
    store.prune(50, u64::MAX).unwrap();
    assert_eq!(agents(&store), [200, 300, 301]);
    assert_eq!(blobs(), 2);
    assert!(store.blob(&loose).is_ok());

    history(&store, 400, AgentState::Done, b"recent");
    store.prune(0, 1).unwrap();
    assert_eq!(
        agents(&store),
        [200, 300, 301],
        "too big: finished work goes"
    );

    std::fs::write(dir.path().join("mine.txt"), "keep").unwrap();
    std::fs::write(dir.path().join("blobs/notes.txt"), "keep").unwrap();
    store.wipe().unwrap();
    assert!(store.load().unwrap().is_empty());
    assert_eq!(blobs(), 1);
    assert!(dir.path().join("mine.txt").exists());
}

#[test]
fn a_recording_goes_when_the_work_is_accepted_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    history(&store, 100, AgentState::Done, b"output");
    let film = store.put_blob(b"film").unwrap();
    let shown = Evidence {
        id: 150,
        claim_id: 102,
        kind: EvidenceKind::Recording,
        level: Level::Observed,
        passed: true,
        tree_hash: "tree".into(),
        summary: "2 steps".into(),
        subject: "It opens".into(),
        blob: Some(film.clone()),
        created_at: now(),
    };
    store.record_all(&[Change::Evidence(shown)]).unwrap();
    store.prune(0, u64::MAX).unwrap();
    assert!(store.blob(&film).is_ok(), "nobody has seen it yet");

    let accepted = |at| Task {
        id: 101,
        agent_id: 100,
        title: "fix it".into(),
        created_at: 11,
        finished_at: Some(19),
        reviewed_at: Some(at),
        outcome: None,
    };
    store.record_all(&[Change::Task(accepted(now()))]).unwrap();
    store.prune(0, u64::MAX).unwrap();
    assert!(store.blob(&film).is_ok(), "it can still be taken back");
    store.record_all(&[Change::Task(accepted(20))]).unwrap();
    store.prune(0, u64::MAX).unwrap();
    assert!(store.blob(&film).is_err());
    let left = std::fs::read_dir(dir.path().join("blobs")).unwrap().count();
    assert_eq!(left, 1, "the output of the check stays");
}

#[test]
fn a_history_of_the_first_alibi_opens_and_work_sent_back_is_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    let task = |id, outcome| Task {
        id,
        agent_id: 100,
        title: "fix it".into(),
        created_at: 11,
        finished_at: Some(19),
        reviewed_at: Some(20),
        outcome,
    };
    let store = Store::open(dir.path()).unwrap();
    store.record_all(&[Change::Task(task(1, None))]).unwrap();
    drop(store);
    let old = rusqlite::Connection::open(dir.path().join("alibi.db")).unwrap();
    old.execute_batch("ALTER TABLE tasks DROP COLUMN outcome; PRAGMA user_version = 3;")
        .unwrap();
    drop(old);

    let store = Store::open(dir.path()).unwrap();
    let new = [
        task(2, Some(Outcome::SentBack)),
        task(3, Some(Outcome::Failed)),
    ];
    store.record_all(&new.clone().map(Change::Task)).unwrap();
    let read = store.load().unwrap().into_iter();
    let read: Vec<Task> = read
        .filter_map(|c| match c {
            Change::Task(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(read, [&[task(1, None)][..], &new[..]].concat());
    assert_eq!(
        (read[0].accepted_at(), read[0].accepted_as()),
        (Some(20), None)
    );
    assert_eq!(
        (read[1].accepted_at(), read[1].sent_back_at()),
        (None, Some(20))
    );
    assert_eq!(read[2].accepted_as(), Some(Verdict::Failed));
}
