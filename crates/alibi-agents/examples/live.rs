//! End to end check against the installed Claude Code: `cargo run -p alibi-agents --example live`.
//! It uses a haiku prompt in a temporary folder and spends a little of the subscription.

use std::time::{Duration, Instant};

use alibi_agents::launch::{ClaudeOptions, claude};
use alibi_agents::{McpServer, Receiver, Session, Size, Translation, Translator, servers};
use alibi_core::{Agent, AgentState, Change, new_id, now};

const PROMPT: &str = "Do these steps in order, one tool call each, never retry. \
1) Bash: ls no-such-file-alibi 2) Write note.txt with the text hello. 3) Bash: echo alibi-live \
4) Bash: mkdir made-by-alibi 5) Launch one general-purpose subagent with description \
'say hi' whose only job is to run the Bash command: echo alibi-sub. 6) Call the alibi tool \
declare_claim with the text 'The note exists', then attach_evidence to it with kind files, \
passed true, summary 'note.txt written', subject note.txt. Then answer ok.";

fn print(out: &Translation) {
    for change in &out.changes {
        match change {
            Change::Agent(a) => println!("agent    {} [{}] {}", a.name, a.model, a.state.as_str()),
            Change::AgentState { state, .. } => println!("state    {}", state.as_str()),
            Change::Waiting { question, .. } => println!("waiting  {question:?}"),
            Change::Task(t) => {
                let done = t.finished_at.map_or("open", |_| "finished");
                println!("task     {} ({done})", t.title);
            }
            Change::Event(e) => {
                let kind = e.kind.as_str();
                println!(
                    "event    {kind} {} {}ms {}",
                    e.tool, e.duration_ms, e.summary
                );
            }
            Change::Claim(c) => println!("claim    {}", c.text),
            Change::Evidence(e) => println!("evidence {} {}", e.level.as_str(), e.summary),
            other => println!("{other:?}"),
        }
    }
    for o in &out.observed {
        println!("observed `{}` exit {:?}", o.command, o.exit_code);
    }
    for e in &out.edited {
        println!("edited   {}", e.path);
    }
}

fn main() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("alibi-live-{}", std::process::id()));
    let work = base.join("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let receiver = Receiver::start()?;
    let mcp = McpServer::start(alibi_agents::Role::Claude)?;
    let mcp_config = base.join("mcp.json");
    std::fs::write(&mcp_config, mcp.config_json()).map_err(|e| e.to_string())?;
    let plan = claude(ClaudeOptions {
        resume: None,
        model: Some("haiku".into()),
        hook_url: receiver.url().into(),
        settings_dir: base.join("settings"),
        mcp_config: Some(mcp_config),
    });
    plan.write_settings()?;

    let agent = Agent {
        id: new_id(),
        project_id: new_id(),
        parent_id: None,
        name: "live".into(),
        kind: "claude".into(),
        model: "haiku".into(),
        is_local: false,
        cwd: work.display().to_string(),
        state: AgentState::Starting,
        external_id: Some(plan.session_id.clone()),
        started_at: now(),
        ended_at: None,
    };
    let mut translator = Translator::new(agent);

    let mut args = plan.args.clone();
    args.extend(
        [
            "-p",
            PROMPT,
            "--permission-mode",
            "default",
            "--allowedTools",
        ]
        .map(String::from),
    );
    args.extend(["Bash(ls:*)", "Bash(echo:*)", "Write", "Agent"].map(String::from));
    let size = Size {
        cols: 120,
        rows: 40,
    };
    let session = Session::start(&plan.program, &args, &work, size)?;

    let start = Instant::now();
    let mut ended = None;
    while start.elapsed() < Duration::from_secs(150) {
        if let Ok(payload) = receiver.events().recv_timeout(Duration::from_millis(200)) {
            print(&translator.translate(&payload));
        }
        for declared in mcp.calls().try_iter() {
            print(&Translation {
                changes: translator.declared(declared),
                ..Default::default()
            });
        }
        if ended.is_none() && session.exit_code().is_some() {
            ended = Some(Instant::now());
        }
        if ended.is_some_and(|at| at.elapsed() > Duration::from_secs(2)) {
            break;
        }
    }
    println!("exit     {:?}", session.exit_code());
    println!("ports    {:?}", servers::scan(&session.process_ids()));
    println!("--- screen\n{}", session.screen());
    Ok(())
}
