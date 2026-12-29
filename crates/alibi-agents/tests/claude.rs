//! The real Claude Code against a made-up model on this computer: nothing leaves it and no
//! account is used. It proves that what Alibi answers to a permission does what it says.
//! `cargo test -p alibi-agents --test claude -- --ignored`

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alibi_agents::launch::{ClaudeOptions, claude};
use alibi_agents::{Receiver, Reply, Translator};
use alibi_core::{Agent, AgentState};
use serde_json::{Value, json};
use tiny_http::{Header, Response, Server};

/// Asks for one command, and says "Done." once it hears what came of it.
fn model(command: &'static str) -> (Arc<Server>, String, std::sync::mpsc::Receiver<Value>) {
    let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
    let url = format!("http://{}", server.server_addr());
    let (heard, results) = std::sync::mpsc::channel();
    let answers = server.clone();
    std::thread::spawn(move || {
        for mut request in answers.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            if !request.url().starts_with("/v1/messages") || request.url().contains("count") {
                let _ = request.respond(Response::from_string("{}").with_status_code(404));
                continue;
            }
            let last = asked["messages"].as_array().and_then(|m| m.last()).cloned();
            let blocks = last.unwrap_or_default()["content"].clone();
            let result = blocks.as_array().into_iter().flatten();
            let result = result.clone().find(|b| b["type"] == "tool_result").cloned();
            let tools = asked["tools"].as_array().into_iter().flatten();
            let can = tools.clone().any(|t| t["name"] == "Bash");
            let block = match &result {
                None if can => json!({ "type": "tool_use", "id": "toolu_1", "name": "Bash",
                                       "input": { "command": command } }),
                _ => json!({ "type": "text", "text": "Done." }),
            };
            if let Some(result) = result {
                let _ = heard.send(result);
            }
            let calls = block["type"] == "tool_use";
            let (start, delta) = match calls {
                true => (
                    json!({ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {} }),
                    json!({ "type": "input_json_delta",
                            "partial_json": block["input"].to_string() }),
                ),
                false => (
                    json!({ "type": "text", "text": "" }),
                    json!({ "type": "text_delta", "text": block["text"] }),
                ),
            };
            let stop = if calls { "tool_use" } else { "end_turn" };
            let usage = json!({ "input_tokens": 1, "output_tokens": 1 });
            let events = [
                json!({ "type": "message_start", "message": { "id": "msg_1", "type": "message",
                        "role": "assistant", "model": asked["model"], "content": [],
                        "stop_reason": null, "stop_sequence": null, "usage": usage } }),
                json!({ "type": "content_block_start", "index": 0, "content_block": start }),
                json!({ "type": "content_block_delta", "index": 0, "delta": delta }),
                json!({ "type": "content_block_stop", "index": 0 }),
                json!({ "type": "message_delta", "usage": usage,
                        "delta": { "stop_reason": stop, "stop_sequence": null } }),
                json!({ "type": "message_stop" }),
            ];
            let said = events.map(|e| {
                let kind = e["type"].as_str().unwrap_or_default().to_string();
                format!("event: {kind}\ndata: {e}\n\n")
            });
            let kind = Header::from_bytes("Content-Type", "text/event-stream").unwrap();
            let _ = request.respond(Response::from_string(said.concat()).with_header(kind));
        }
    });
    (server, url, results)
}

/// Runs it until it ends, answering the one permission it asks. Returns what the model heard.
fn run(folder: &Path, reply: Reply) -> Value {
    let project = folder.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let (server, url, results) = model("echo made > made.txt");
    let receiver = Receiver::start().unwrap();
    let plan = claude(ClaudeOptions {
        resume: None,
        model: Some("claude-haiku-4-5".into()),
        phone: None,
        chrome: false,
        effort: String::new(),
        instructions: String::new(),
        hook_url: receiver.url().into(),
        settings_dir: folder.into(),
        mcp_config: None,
        status_line: None,
    });
    plan.write_settings().unwrap();
    let mut child = Command::new(&plan.program)
        .args([
            "-p",
            "--no-session-persistence",
            "--permission-mode",
            "default",
        ])
        .args(&plan.args)
        .args(["--", "Go"])
        .current_dir(&project)
        // Nothing of the user: their settings, their account.
        .env("CLAUDE_CONFIG_DIR", folder.join("home"))
        .env("ANTHROPIC_BASE_URL", &url)
        .env("ANTHROPIC_API_KEY", "made-up")
        .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut translator = Translator::new(Agent {
        id: 1,
        project_id: 1,
        parent_id: None,
        name: "main".into(),
        kind: "claude".into(),
        model: String::new(),
        is_local: false,
        cwd: project.display().to_string(),
        state: AgentState::Starting,
        external_id: None,
        started_at: 0,
        ended_at: None,
    });
    let start = Instant::now();
    let mut asked = 0;
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "it did not end");
        let Ok(event) = receiver.events().recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        translator.translate(&event);
        if let Some(ask) = translator.asks().first().cloned() {
            asked += 1;
            // It really waits: nothing is done before the answer.
            std::thread::sleep(Duration::from_secs(2));
            assert!(!project.join("made.txt").exists());
            assert!(receiver.answer(ask.held, &ask.said(&reply).unwrap()));
            translator.replied(ask.held, reply == Reply::Terminal);
        }
    }
    server.unblock();
    assert_eq!(asked, 1);
    results.recv_timeout(Duration::from_secs(5)).unwrap()
}

#[test]
#[ignore = "needs Claude Code installed"]
fn only_a_yes_runs_the_command() {
    let base = std::env::temp_dir().join(format!("alibi-claude-{}", std::process::id()));
    let made = |name: &str| base.join(name).join("project/made.txt").exists();

    let heard = run(&base.join("yes"), Reply::Allow);
    assert!(made("yes"), "{heard}");
    assert_ne!(heard["is_error"], true, "{heard}");

    let heard = run(&base.join("no"), Reply::Deny);
    assert!(!made("no"));
    assert!(heard.to_string().contains("did not allow this"), "{heard}");

    // Nobody can answer in a terminal here, so without a yes it does not run.
    let heard = run(&base.join("terminal"), Reply::Terminal);
    assert!(!made("terminal"), "{heard}");
    std::fs::remove_dir_all(base).unwrap();
}
