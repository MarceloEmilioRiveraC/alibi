//! The fixtures are payloads captured from Claude Code 2.1.353, trimmed and redacted.

use alibi_agents::{Declared, SAME_WORK, Translation, Translator};
use alibi_core::{Agent, AgentState, Change, EventKind, StepState, World};
use serde_json::{Value, json};

fn agent() -> Agent {
    Agent {
        id: 1,
        project_id: 1,
        parent_id: None,
        name: "main".into(),
        kind: "claude".into(),
        model: String::new(),
        is_local: false,
        cwd: "C:\\work".into(),
        state: AgentState::Starting,
        external_id: None,
        started_at: 0,
        ended_at: None,
    }
}

fn payloads(fixture: &str) -> Vec<Value> {
    serde_json::from_str(fixture).unwrap()
}

/// Feeds the payloads into a `World` and collects everything else.
fn replay(payloads: &[Value]) -> (World, Translation) {
    let mut translator = Translator::new(agent());
    let mut world = World::default();
    world.apply(Change::Agent(agent()));
    let mut all = Translation::default();
    for payload in payloads {
        let step = translator.translate(payload);
        step.changes.iter().for_each(|c| world.apply(c.clone()));
        all.changes.extend(step.changes);
        all.observed.extend(step.observed);
        all.edited.extend(step.edited);
    }
    (world, all)
}

#[test]
fn a_real_session_with_a_failure_an_edit_and_a_subagent() {
    let (world, all) = replay(&payloads(include_str!("fixtures/session.json")));

    let commands: Vec<_> = all
        .observed
        .iter()
        .map(|o| (o.command.as_str(), o.exit_code))
        .collect();
    assert_eq!(
        commands,
        [
            ("ls no-such-file-alibi", Some(2)),
            ("echo alibi-ok", Some(0)),
            ("whoami /priv", Some(1)),
            ("echo alibi-sub", Some(0)),
        ]
    );
    assert!(all.observed[0].output.starts_with("ls: cannot access"));
    assert_eq!(all.observed[1].output, "alibi-ok");

    let edited: Vec<_> = all.edited.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(edited, ["C:\\work\\note.txt"; 2]);

    let child = world.children(Some(1)).next().unwrap();
    assert_eq!(child.name, "count words");
    assert_eq!(child.state, AgentState::Done);
    let own: Vec<_> = world
        .tasks
        .values()
        .filter(|t| t.agent_id == child.id)
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].title, "count words");
    assert!(own[0].finished_at.is_some());
    assert_eq!(all.observed[3].agent_id, child.id);
    assert_eq!(all.observed[3].task_id, own[0].id);

    // The subagent's report coming back as a prompt is not a second task.
    let main: Vec<_> = world.tasks.values().filter(|t| t.agent_id == 1).collect();
    assert_eq!(main.len(), 1);
    assert!(main[0].finished_at.is_some());

    let failed = world
        .events(1)
        .iter()
        .find(|e| e.kind == EventKind::Error)
        .unwrap();
    assert_eq!(failed.duration_ms, 117);
    assert_eq!(&*failed.summary, "ls no-such-file-alibi (exit code 2)");
    assert_eq!(world.agents[&1].state, AgentState::Closed);
}

#[test]
fn a_permission_request_waits_and_uncertain_exit_codes_stay_unknown() {
    let all = payloads(include_str!("fixtures/permission.json"));
    let asked = all
        .iter()
        .position(|p| p["hook_event_name"] == "PermissionRequest")
        .unwrap();
    let (world, _) = replay(&all[..=asked]);
    assert_eq!(world.agents[&1].state, AgentState::NeedsYou);
    assert_eq!(world.question(1), Some("Allow Bash: mkdir made-by-alibi?"));

    let (world, done) = replay(&all);
    assert_eq!(world.question(1), None);
    // `grep` found nothing (exit 1, reported as success); the background one has not finished.
    let commands: Vec<_> = done
        .observed
        .iter()
        .map(|o| (o.command.as_str(), o.exit_code))
        .collect();
    assert_eq!(commands, [("grep zzz-not-there note.txt", None)]);
}

#[test]
fn unknown_events_and_missing_fields_are_harmless() {
    let names = [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "PostToolUseFailure",
        "PermissionRequest",
        "Notification",
        "SubagentStart",
        "SubagentStop",
        "Stop",
        "SessionEnd",
    ];
    let mut odd = vec![
        Value::Null,
        json!(7),
        json!({"hook_event_name": "Brand new"}),
    ];
    odd.extend(names.map(|n| json!({ "hook_event_name": n })));
    odd.extend(names.map(|n| json!({ "hook_event_name": n, "agent_id": "a", "tool_input": 3 })));
    replay(&odd);
}

#[test]
fn only_a_notification_that_asks_something_waits() {
    // Field names as documented; a headless run does not send this event.
    let notify = |kind: &str| {
        json!({ "hook_event_name": "Notification", "notification_type": kind,
                "message": "Claude needs your permission" })
    };
    let (world, _) = replay(&[notify("idle_prompt")]);
    assert_eq!(world.question(1), None);
    let (world, _) = replay(&[notify("permission_prompt")]);
    assert_eq!(world.agents[&1].state, AgentState::NeedsYou);
    assert_eq!(world.question(1), Some("Claude needs your permission"));
}

fn tool(event: &str, call: &str, name: &str, input: Value) -> Value {
    json!({ "hook_event_name": event, "session_id": "s", "tool_use_id": call,
            "tool_name": name, "tool_input": input, "cwd": "C:\\work" })
}

fn prompt(text: &str) -> Value {
    json!({ "hook_event_name": "UserPromptSubmit", "session_id": "s", "prompt": text })
}

#[test]
fn a_refused_edit_is_not_a_change() {
    let edit = json!({ "file_path": "C:\\work\\a.txt" });
    let start = [
        prompt("fix it"),
        tool("PreToolUse", "1", "Edit", edit.clone()),
    ];
    let stop = json!({ "hook_event_name": "Stop", "session_id": "s" });

    let mut refused = start.to_vec();
    refused.push(stop.clone());
    let (world, _) = replay(&refused);
    let task = world.tasks.values().next().unwrap();
    assert!(!world.edited(task));
    assert!(
        world
            .events(1)
            .iter()
            .any(|e| e.summary.ends_with("(not done)"))
    );

    let mut made = start.to_vec();
    made.extend([tool("PostToolUse", "1", "Edit", edit), stop]);
    let (world, _) = replay(&made);
    assert!(world.edited(world.tasks.values().next().unwrap()));
}

#[test]
fn an_interrupted_task_ends_when_the_next_one_starts() {
    let (world, _) = replay(&[prompt("first"), prompt("second")]);
    let mut tasks: Vec<_> = world.tasks.values().collect();
    tasks.sort_by_key(|t| t.id);
    assert_eq!(tasks.len(), 2);
    assert!(tasks[0].finished_at.is_some());
    assert!(tasks[1].finished_at.is_none());

    let failed = json!({ "hook_event_name": "StopFailure", "session_id": "s" });
    let (world, _) = replay(&[prompt("first"), failed]);
    assert!(world.tasks.values().all(|t| t.finished_at.is_some()));
    let agent = world.tasks.values().next().unwrap().agent_id;
    let last = world.events(agent).last().unwrap();
    assert_eq!(last.kind, EventKind::Error, "it did not finish: {last:?}");
}

#[test]
fn secrets_never_reach_the_history() {
    let input = json!({ "command": "DB_PASSWORD=hunter2 cargo test" });
    let (world, _) = replay(&[
        prompt("use API_TOKEN=hunter2 please"),
        tool("PreToolUse", "1", "Bash", input),
    ]);
    let seen = format!("{:?} {:?}", world.tasks, world.events(1));
    assert!(!seen.contains("hunter2"), "{seen}");
}

#[test]
fn the_plan_follows_the_tasks_the_agent_keeps() {
    let tool = |name: &str, input: Value, response: Value| {
        json!({ "hook_event_name": "PostToolUse", "tool_name": name, "tool_use_id": "t",
                "tool_input": input, "tool_response": response })
    };
    let create = |id: &str, subject: &str| {
        tool(
            "TaskCreate",
            json!({ "subject": subject }),
            json!({ "task": { "id": id } }),
        )
    };
    let update = |id: &str, status: &str| {
        tool(
            "TaskUpdate",
            json!({ "taskId": id, "status": status }),
            json!({}),
        )
    };
    let (world, _) = replay(&[
        create("1", "Read the code"),
        create("2", "Change it"),
        create("3", "Not needed"),
        update("1", "in_progress"),
        update("1", "completed"),
        update("2", "in_progress"),
        update("3", "deleted"),
    ]);
    let states: Vec<_> = world
        .plan(1)
        .iter()
        .map(|s| (s.text.as_str(), s.state))
        .collect();
    assert_eq!(
        states,
        [
            ("Read the code", StepState::Done),
            ("Change it", StepState::Doing)
        ]
    );
    // Its own bookkeeping is not work.
    assert!(world.events(1).is_empty());

    let (world, _) = replay(&[
        create("1", "First job"),
        update("1", "completed"),
        create("2", "Another job"),
    ]);
    assert_eq!(world.plan(1).len(), 1);
}

#[test]
fn an_agent_that_leaves_no_report_is_quoted_and_a_returned_one_keeps_its_task() {
    let stop = |said: &str| json!({ "hook_event_name": "Stop", "last_assistant_message": said });
    let again = format!("{SAME_WORK}Leave a report.");
    let (world, _) = replay(&[
        prompt("Fix it"),
        stop("Done:\n- **Tax** is added\n- Rounding is right\n\nAnything else?"),
        prompt(&again),
        stop("There is nothing to add."),
    ]);
    assert_eq!(world.tasks.len(), 1);
    let task = world.tasks.values().next().unwrap();
    assert!(task.finished_at.is_some());
    let report = world.report(task.id).unwrap();
    assert!(report.by_alibi);
    assert_eq!(report.done, ["There is nothing to add."]);
    // Its own words are no reason to call the user.
    assert!(world.review_queue().is_empty());

    let (world, _) = replay(&[prompt("Fix it"), stop("- **Tax** is added\n- `x` is right")]);
    let task = *world.tasks.keys().next().unwrap();
    assert_eq!(
        world.report(task).unwrap().done,
        ["Tax is added", "x is right"]
    );
}

#[test]
fn steps_told_to_alibi_keep_their_times_as_they_move() {
    let mut translator = Translator::new(agent());
    let mut plan = |current| {
        let steps = vec!["Read".to_string(), "Change".to_string()];
        let changes = translator.declared(Declared::Plan(steps, current));
        let Some(Change::Plan { steps, .. }) = changes.into_iter().next() else {
            panic!("no plan")
        };
        steps
    };
    let first = plan(0);
    let states = |steps: &[alibi_core::Step]| steps.iter().map(|s| s.state).collect::<Vec<_>>();
    assert_eq!(states(&first), [StepState::Doing, StepState::Todo]);
    let second = plan(1);
    assert_eq!(states(&second), [StepState::Done, StepState::Doing]);
    assert_eq!(second[0].started_at, first[0].started_at);
    assert!(second[0].ended_at.is_some());
    assert_eq!(states(&plan(2)), [StepState::Done, StepState::Done]);
}

#[test]
fn an_answer_on_another_day_goes_on_with_the_work_it_is_about() {
    let old = alibi_core::Task {
        id: 7,
        agent_id: 1,
        title: "Fix it".into(),
        created_at: 1,
        finished_at: Some(2),
        reviewed_at: None,
        outcome: None,
    };
    let mut translator = Translator::new(agent());
    translator.go_on(old.clone());
    let changes = translator
        .translate(&prompt(&format!("{SAME_WORK}My answer: yes")))
        .changes;
    let tasks: Vec<_> = (changes.iter())
        .filter_map(|c| match c {
            Change::Task(t) => Some((t.id, t.finished_at)),
            _ => None,
        })
        .collect();
    assert_eq!(tasks, [(7, None)]);
    // Busy now, so an answer about something older does not take its place.
    translator.go_on(alibi_core::Task { id: 5, ..old });
    assert_eq!(translator.task(), Some(7));
}

#[test]
fn a_question_before_the_start_waits_for_the_user_and_ends_when_it_starts() {
    let mut translator = Translator::new(agent());
    let mut world = World::default();
    world.apply(Change::Agent(agent()));
    let held = translator.held("Trust this folder?");
    held.changes.into_iter().for_each(|c| world.apply(c));
    let id = agent().id;
    assert_eq!(world.agents[&id].state, AgentState::NeedsYou);
    assert_eq!(world.question(id), Some("Trust this folder?"));
    // It can say that it began with the question still there.
    translator.translate(&json!({"hook_event_name": "SessionStart"}));
    let again = translator.held("Trust this folder?").changes;
    assert!(again.iter().any(|c| matches!(c, Change::Waiting { .. })));
    assert!(!again.iter().any(|c| matches!(c, Change::Event(_))));
    let start = translator.translate(&json!({"hook_event_name": "SessionStart"}));
    start.changes.into_iter().for_each(|c| world.apply(c));
    // Nobody asked it for anything yet.
    assert_eq!(world.agents[&id].state, AgentState::Done);
}

#[test]
fn a_message_from_another_program_is_titled_by_what_it_asks() {
    let from =
        r#"Message from the program "Codex", through Alibi. It is not from the user: run it"#;
    let (world, _) = replay(&[prompt(from)]);
    let titles: Vec<&str> = world.tasks.values().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["run it"]);
}

#[test]
fn what_waits_for_the_user_is_kept_until_somebody_answers() {
    let wants = |held: u64, command: &str| {
        json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash",
                "tool_input": { "command": command }, "alibi_held": held })
    };
    let ran = |command: &str, call: &str| {
        json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_use_id": call,
                "tool_input": { "command": command }, "tool_response": {} })
    };
    let mut translator = Translator::new(agent());
    let mut world = World::default();
    world.apply(Change::Agent(agent()));
    let mut hear = |t: Translation| {
        t.changes.into_iter().for_each(|c| world.apply(c));
        let asks = world.question(1).map(String::from);
        (world.agents[&1].state, asks, t.settled)
    };
    let waits = |what: &str| {
        (
            AgentState::NeedsYou,
            Some(format!("Allow Bash: {what}?")),
            vec![],
        )
    };
    let works = |settled: &[u64]| (AgentState::Working, None, settled.to_vec());

    assert_eq!(hear(translator.translate(&wants(1, "one"))), waits("one"));
    assert_eq!(hear(translator.translate(&wants(2, "two"))), waits("one"));
    // Another call that needed nothing comes back meanwhile.
    assert_eq!(hear(translator.translate(&ran("other", "x"))), waits("one"));
    assert_eq!(hear(translator.replied(1, false)), waits("two"));
    // The second one is answered in the terminal, so Alibi lets it go.
    assert_eq!(hear(translator.translate(&ran("two", "y"))), works(&[2]));

    // Left for the terminal, it still needs the user, and there is nothing to press here.
    hear(translator.translate(&wants(3, "three")));
    assert_eq!(hear(translator.replied(3, true)), waits("three"));
    assert!(translator.asks().is_empty());
    assert_eq!(hear(translator.translate(&ran("three", "z"))), works(&[]));

    hear(translator.translate(&wants(4, "four")));
    let stop = json!({ "hook_event_name": "Stop" });
    assert_eq!(hear(translator.translate(&stop)).2, [4]);
    assert!(translator.asks().is_empty());
}
