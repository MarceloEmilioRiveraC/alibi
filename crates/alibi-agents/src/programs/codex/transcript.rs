//! What Codex says, with what it only writes down.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alibi_core::Usage;
use serde_json::{Value, json};

use super::super::follow::{File, percent, tells};
use super::super::{patch, rename, text, with_exit};

/// How long a command waits for its exit code. Codex writes it down when the model goes on.
const PATIENCE: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Ears {
    main: Option<PathBuf>,
    files: HashMap<PathBuf, File>,
    exits: HashMap<String, i64>,
    /// Commands that ended and whose exit code is not known.
    waiting: Vec<(Value, Instant)>,
    /// The agents it launched, by the call that did it.
    launched: HashMap<String, String>,
    usage: Usage,
}

/// Its tools for other agents, and how people say them. Their names come with the group they are
/// in, which changes: `collaborationspawn_agent`.
const TEAM: [(&str, &str); 7] = [
    ("spawn_agent", "Task"),
    ("wait_agent", "Waits for its agents"),
    ("list_agents", "Looks at its agents"),
    ("send_message", "Writes to an agent"),
    ("followup_task", "Gives an agent more to do"),
    ("interrupt_agent", "Stops an agent"),
    ("close_agent", "Closes an agent"),
];

fn of_the_team(tool: &str) -> Option<&'static str> {
    let own = |(name, _): &&(&str, &str)| tool.ends_with(name) && !tool.starts_with("mcp__");
    TEAM.iter().find(own).map(|(_, people)| *people)
}

impl Ears {
    pub fn hear(&mut self, mut said: Value) -> Vec<Value> {
        let main = text(&said, "agent_id").is_empty();
        if let Some(path) = said["transcript_path"].as_str().map(PathBuf::from) {
            self.files.entry(path.clone()).or_default();
            if main {
                self.main = Some(path);
            }
        }
        let mut out = Vec::new();
        self.read(&mut out);
        // Whatever it does next, it already knows how these ended.
        self.settle(&said, &mut out);
        // It only looks at what it would do, and never says how that ended.
        if said["review_only"] == true {
            return out;
        }
        let team = of_the_team(text(&said, "tool_name"));
        match team.unwrap_or(text(&said, "tool_name")) {
            "Bash" if said["hook_event_name"] == "PostToolUse" => {
                self.waiting.push((said, Instant::now()));
            }
            "apply_patch" if said["hook_event_name"] != "PermissionRequest" => {
                let patch = text(&said["tool_input"], "command").to_string();
                out.extend(patch::split(said, &patch));
            }
            "update_plan" => {
                let steps = said["tool_input"]["plan"].as_array().into_iter().flatten();
                let step = |s: &Value| json!({ "content": s["step"], "status": s["status"] });
                let todos: Vec<_> = steps.map(step).collect();
                said["tool_input"] = json!({ "todos": todos });
                rename(&mut said, "TodoWrite", &[]);
                out.push(said);
            }
            "Task" if said["tool_input"].is_object() => {
                let input = &mut said["tool_input"];
                if let Some(name) = input["task_name"].as_str() {
                    input["description"] = json!(name.replace('_', " "));
                } else {
                    input["description"] = input["message"].clone();
                }
                rename(&mut said, "Task", &[("agent_type", "subagent_type")]);
                let answer = &said["tool_response"];
                let read = answer.as_str().and_then(|a| serde_json::from_str(a).ok());
                let answer: Value = read.unwrap_or_else(|| answer.clone());
                let launched = self.launched.get(text(&said, "tool_use_id"));
                let id = launched.map(String::as_str).or(answer["agent_id"].as_str());
                if let Some(id) = id.map(str::to_string) {
                    said["tool_response"] = json!({ "agentId": id });
                }
                out.push(said);
            }
            people if team.is_some() => {
                said["tool_name"] = json!(people);
                said["tool_input"] = json!({});
                out.push(said);
            }
            _ if said.is_object() => out.push(said),
            _ => {}
        }
        out
    }

    fn settle(&mut self, now: &Value, out: &mut Vec<Value>) {
        let event = text(now, "hook_event_name");
        let all = std::mem::take(&mut self.waiting);
        for (mut said, since) in all {
            let over = match event {
                "Stop" | "UserPromptSubmit" => true,
                // The others go on.
                "SubagentStop" => text(&said, "agent_id") == text(now, "agent_id"),
                _ => false,
            };
            let code = self.exits.remove(text(&said, "tool_use_id"));
            if code.is_none() && !over && since.elapsed() < PATIENCE {
                self.waiting.push((said, since));
                continue;
            }
            let output = text(&said, "tool_response").to_string();
            with_exit(&mut said, code, &output);
            out.push(said);
        }
    }

    fn read(&mut self, out: &mut Vec<Value>) {
        let mut usage = self.usage;
        for (path, file) in &mut self.files {
            let main = self.main.as_ref() == Some(path);
            let old = !std::mem::replace(&mut file.begun, true);
            for line in file.more(path).unwrap_or_default() {
                let said = &line["payload"];
                match text(said, "type") {
                    "function_call_output" | "custom_tool_call_output" => {
                        if let Some(code) = exit_code(&said["output"]) {
                            self.exits.insert(text(said, "call_id").into(), code);
                        }
                    }
                    // The newer models run a program that runs the commands, and what comes back is
                    // about that program.
                    "item_completed" => {
                        let item = &said["item"];
                        if let Some(code) = item["exit_code"].as_i64() {
                            self.exits.insert(text(item, "id").into(), code);
                        }
                        if text(item, "type") == "SubAgentActivity" && item["kind"] == "started" {
                            let child = text(item, "agent_thread_id").to_string();
                            self.launched.insert(text(item, "id").into(), child);
                        }
                    }
                    "token_count" if main => read_usage(said, &mut usage),
                    // Nobody tells it with a hook when the user stops it.
                    "turn_aborted" if main && !old => out.push(json!({
                        "hook_event_name": "Notification",
                        "notification_type": "idle_prompt",
                    })),
                    _ => {}
                }
            }
        }
        if usage != self.usage {
            self.usage = usage;
            out.push(tells(usage));
        }
    }
}

/// The model reads it in the first lines of what came back.
fn exit_code(output: &Value) -> Option<i64> {
    let parts = output.as_array().into_iter().flatten();
    let whole = parts.filter_map(|p| p["text"].as_str()).collect::<String>();
    let words = output.as_str().unwrap_or(&whole);
    let head = words.lines().take_while(|l| *l != "Output:").take(6);
    let marks = ["Process exited with code ", "Exit code: "];
    let mut codes = head.filter_map(|l| marks.iter().find_map(|m| l.strip_prefix(m)));
    codes.next()?.trim().parse().ok()
}

fn read_usage(said: &Value, usage: &mut Usage) {
    let info = &said["info"];
    let used = &info["last_token_usage"]["total_tokens"];
    let taken = percent(used, &info["model_context_window"]);
    usage.context_percent = taken.or(usage.context_percent);
    let limits = &said["rate_limits"];
    for window in [&limits["primary"], &limits["secondary"]] {
        let used = window["used_percent"].as_f64().map(|n| n as f32);
        let resets = window["resets_at"].as_i64().map(|s| s * 1000);
        match window["window_minutes"].as_u64() {
            Some(300) => (usage.five_hour_percent, usage.five_hour_resets) = (used, resets),
            Some(10_080) => (usage.seven_day_percent, usage.seven_day_resets) = (used, resets),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_command_is_told_with_how_it_ended() {
        let name = format!("alibi-transcript-{}.jsonl", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, "half a line of before\n").unwrap();
        let write = |payload: Value| {
            let mut file = std::fs::File::options().append(true).open(&path).unwrap();
            writeln!(file, "{}", json!({ "payload": payload })).unwrap();
        };
        let mut ears = Ears::default();
        let hook = |event: &str, call: &str| {
            json!({ "hook_event_name": event, "tool_name": "Bash", "tool_use_id": call,
                    "tool_input": { "command": "x" }, "tool_response": "said",
                    "transcript_path": path })
        };
        assert!(ears.hear(hook("PostToolUse", "a")).is_empty());
        assert!(ears.hear(hook("PostToolUse", "b")).is_empty());
        let ended = |call: &str, code: i32| {
            json!({ "type": "function_call_output", "call_id": call,
                    "output": format!("Wall time: 1\nProcess exited with code {code}\nOutput:\nx") })
        };
        write(ended("a", 0));
        write(ended("b", 3));
        write(
            json!({ "type": "token_count", "info": { "model_context_window": 200,
            "last_token_usage": { "total_tokens": 50 } },
            "rate_limits": { "primary": { "used_percent": 12.5, "window_minutes": 300 } } }),
        );
        let heard = ears.hear(Value::Null);
        assert_eq!(heard[0]["usage"]["context_percent"], 25.);
        assert_eq!(heard[0]["usage"]["five_hour_percent"], 12.5);
        assert_eq!(heard[1]["tool_response"]["stdout"], "said");
        assert_eq!(heard[2]["error"], "Exit code 3\nsaid");
        // A subagent that ends says nothing about the commands of the others.
        assert!(ears.hear(hook("PostToolUse", "c")).is_empty());
        let child = json!({ "hook_event_name": "SubagentStop", "agent_id": "kid" });
        assert_eq!(ears.hear(child).len(), 1);
        write(ended("c", 5));
        assert_eq!(ears.hear(Value::Null)[0]["error"], "Exit code 5\nsaid");
        let odd = json!({ "hook_event_name": "PreToolUse", "tool_name": "spawn_agent",
                          "tool_input": "text" });
        assert_eq!(ears.hear(odd).len(), 1);
        // A newer model runs its commands from a small program of its own.
        assert!(ears.hear(hook("PostToolUse", "exec-1")).is_empty());
        write(
            json!({ "type": "item_completed", "item": { "type": "CommandExecution",
            "id": "exec-1", "status": "failed", "exit_code": 4 } }),
        );
        assert_eq!(ears.hear(Value::Null)[0]["error"], "Exit code 4\nsaid");
        // An agent it launched: only the file says which one.
        write(
            json!({ "type": "item_completed", "item": { "type": "SubAgentActivity",
            "id": "call_9", "kind": "started", "agent_thread_id": "kid" } }),
        );
        let team = |tool: &str| {
            json!({ "hook_event_name": "PostToolUse", "tool_name": tool, "tool_use_id": "call_9",
                "tool_input": { "task_name": "look_around", "message": "Look" },
                "tool_response": "{\"task_name\":\"/root/look_around\"}", "transcript_path": path })
        };
        let heard = ears.hear(team("collaborationspawn_agent"));
        assert_eq!(heard[0]["tool_name"], "Task");
        assert_eq!(heard[0]["tool_input"]["description"], "look around");
        assert_eq!(heard[0]["tool_response"]["agentId"], "kid");
        let heard = ears.hear(team("collaborationwait_agent"));
        assert_eq!(heard[0]["tool_name"], "Waits for its agents");
        let heard = ears.hear(team("mcp__mail__send_message"));
        assert_eq!(heard[0]["tool_name"], "mcp__mail__send_message");
        // Stopped by the user, and a command nobody knows the end of.
        assert!(ears.hear(hook("PostToolUse", "c")).is_empty());
        write(json!({ "type": "turn_aborted" }));
        let heard = ears.hear(json!({ "hook_event_name": "Stop" }));
        assert_eq!(heard[0]["notification_type"], "idle_prompt");
        assert_eq!(
            heard[1]["tool_response"]["returnCodeInterpretation"],
            "not told"
        );
        assert_eq!(heard[2]["hook_event_name"], "Stop");
        std::fs::remove_file(path).unwrap();
    }
}
