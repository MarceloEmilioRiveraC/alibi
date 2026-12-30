//! Gemini CLI, from its documentation: nobody has tried this with an account yet.
//!
//! It refuses settings of the system that the user can write, so the hooks go in an extension, which
//! its own command takes after the user said yes. Outside of Alibi they do nothing. An extension
//! cannot bring tools for only some sessions, so it cannot declare anything to Alibi.

use std::path::{Path, PathBuf};

use alibi_core::Usage;
use serde_json::{Value, json};

use super::follow::{File, percent, tells};
use super::{
    Hear, Piece, Plan, Program, Told, Wish, only_checked, plain, rename, text, wants, with_exit,
};

/// Of its own, so what runs inside another program does not speak to that session.
const HOOK: &str = "ALIBI_HOOK_GEMINI";

pub struct Gemini;

/// The file with what Alibi tells it when it starts.
const RULES: &str = "ALIBI_RULES";
/// The context of all its models, and the program itself counts with that.
const ROOM: u64 = 1_048_576;
/// Its events, those of the common language and how many milliseconds each may take.
const EVENTS: [(&str, &str, u32); 7] = [
    ("SessionStart", "SessionStart", 5_000),
    ("BeforeAgent", "UserPromptSubmit", 5_000),
    ("BeforeTool", "PreToolUse", 8_000),
    ("AfterTool", "PostToolUse", 5_000),
    ("AfterAgent", "Stop", 8_000),
    ("Notification", "Notification", 5_000),
    ("SessionEnd", "SessionEnd", 5_000),
];

fn home() -> Option<PathBuf> {
    let chosen = std::env::var_os("GEMINI_CLI_HOME").filter(|dir| !dir.is_empty());
    let home = chosen.or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".gemini"))
}

/// PowerShell runs them.
fn hooks() -> Value {
    let call = format!(
        "if ($env:{HOOK}) {{ curl.exe -s --connect-timeout 2 --data-binary '@-' $env:{HOOK} }}; \
         exit 0"
    );
    // In one, because each takes PowerShell a second. What Alibi answers here is nothing.
    let first = call.replace(" }; exit 0", " | Out-Null }; ")
        + &format!("if ($env:{RULES}) {{ Get-Content -Raw -LiteralPath $env:{RULES} }}; exit 0");
    let mut all = json!({});
    for (event, _, wait) in EVENTS {
        let line = if event == "SessionStart" {
            &first
        } else {
            &call
        };
        let hook = json!({ "type": "command", "name": "alibi", "command": line, "timeout": wait });
        all[event] = json!([{ "hooks": [hook] }]);
    }
    json!({ "hooks": all })
}

/// The script behind npm's `gemini.cmd`, which goes through `cmd.exe` and mangles what the user
/// wrote.
fn script(found: &Path) -> Option<PathBuf> {
    let inside = found.parent()?.join("node_modules/@google/gemini-cli");
    let about = std::fs::read_to_string(inside.join("package.json")).ok()?;
    let about: Value = serde_json::from_str(&about).ok()?;
    let bin = &about["bin"];
    let own = bin["gemini"].as_str().or(bin.as_str())?;
    Some(inside.join(own)).filter(|p| p.is_file())
}

/// How to run it: the program, and what goes before the arguments. Whether they arrive as written.
fn run(found: &Path) -> (PathBuf, Vec<String>, bool) {
    match script(found).and_then(|js| Some((crate::find("node")?, js))) {
        Some((node, js)) => (node, vec![js.display().to_string()], true),
        None => {
            let direct = found.extension().is_some_and(|e| e == "exe");
            (found.to_path_buf(), Vec::new(), direct)
        }
    }
}

impl Program for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn name(&self) -> &'static str {
        "Gemini"
    }
    fn account(&self) -> &'static str {
        "Gemini"
    }
    fn about(&self) -> &'static str {
        "In its own terminal, with a Code Assist licence or a paid API key. Google no longer lets personal accounts in."
    }
    fn found(&self) -> Option<PathBuf> {
        crate::find("gemini")
    }

    fn open(&self, wish: Wish) -> Result<Plan, String> {
        let program = self
            .found()
            .ok_or("Gemini CLI was not found on this computer")?;
        let (program, args, whole) = run(&program);
        if !whole && wish.prompt.is_some() {
            return Err(
                "Alibi cannot hand the task to this Gemini. Start it without one and write it there"
                    .into(),
            );
        }
        let mut plan = Plan {
            program: program.display().to_string(),
            args,
            env: vec![(HOOK.into(), wish.hooks.into())],
            ..Plan::default()
        };
        if !wish.instructions.trim().is_empty() {
            let id = uuid::Uuid::new_v4().simple();
            let rules = wish.private.join(format!("gemini-{id}-rules.json"));
            let says = json!({ "hookSpecificOutput": { "hookEventName": "SessionStart",
                                                       "additionalContext": wish.instructions } });
            plan.env.push((RULES.into(), rules.display().to_string()));
            plan.files.push((rules, plain(&says)));
        }
        if let Some(id) = &wish.resume {
            plan.arg("--resume", id);
        }
        if let Some(model) = wish.model {
            plan.arg("--model", model);
        }
        if let Some(prompt) = wish.prompt {
            // With `=`, so one that begins like an option is still a prompt.
            plan.args.push(format!("--prompt-interactive={prompt}"));
        }
        plan.session_id = wish.resume;
        Ok(plan)
    }

    fn told(&self) -> Told {
        Told::Typed
    }

    fn answers_in_silence(&self) -> bool {
        true
    }

    fn box_text(&self, rows: &[String]) -> Option<String> {
        let edge = |row: &String| row.trim_start().starts_with(['▀', '▄']);
        let end = rows.iter().rposition(edge)?;
        // What was asked before looks the same, and only a question would come under it.
        if rows[end..].iter().any(|row| row.contains('│')) {
            return None;
        }
        let start = rows[..end].iter().rposition(edge)?;
        let first = rows[start + 1..end].first()?.trim_start();
        let first = first.strip_prefix(['>', '*'])?;
        let rest = rows[start + 2..end].iter().map(String::as_str);
        let words = std::iter::once(first).chain(rest).map(str::trim);
        let words = words.collect::<Vec<_>>().join("\n");
        let example = words.trim() == "Type your message or @path/to/file";
        Some(if example { String::new() } else { words })
    }

    fn shows_limits(&self) -> Option<&'static str> {
        Some("/stats")
    }

    fn piece(&self) -> Option<Piece> {
        let (home, folder) = (home()?, home()?.join("alibi"));
        let about = json!({ "name": "alibi", "version": "1.0.0",
                            "description": "Tells Alibi what Gemini does, only in the sessions \
                                            that Alibi opens." });
        let pretty = |v: &Value| serde_json::to_string_pretty(v).ok();
        let (program, mut command, _) = run(&self.found()?);
        command.insert(0, program.display().to_string());
        let folder_text = folder.display().to_string();
        // The window says what it does before the user presses, so it does not ask again.
        command.extend(["extensions", "link", &folder_text, "--consent"].map(String::from));
        Some(Piece {
            files: vec![
                (folder.join("gemini-extension.json"), pretty(&about)?),
                (folder.join("hooks/hooks.json"), pretty(&hooks())?),
            ],
            register: Some((
                command,
                home.join("extensions/alibi/.gemini-extension-install.json"),
            )),
        })
    }

    fn costs(&self) -> &'static str {
        "In the sessions you open outside Alibi they tell nothing, but Gemini still runs them, and \
         each step takes about a second more."
    }

    fn listen(&self) -> Hear {
        let mut ears = Ears::default();
        Box::new(move |said| ears.hear(said))
    }

    fn refuse(&self, _: &str, reason: &str) -> Value {
        json!({ "decision": "deny", "reason": reason })
    }
}

#[derive(Default)]
struct Ears {
    /// It gives its calls no number, so what comes back is matched by what was asked.
    open: Vec<(Value, u64)>,
    next: u64,
    /// The agents that it launched and did not come back, by the number of the call.
    children: Vec<(u64, String)>,
    /// What it asks for if it stops now.
    wish: String,
    session: Option<(PathBuf, File)>,
    usage: Usage,
    /// The session was heard, and those that began beside it.
    begun: bool,
    others: Vec<String>,
}

impl Ears {
    fn hear(&mut self, mut said: Value) -> Vec<Value> {
        let mut out = Vec::new();
        let event = text(&said, "hook_event_name");
        let common = EVENTS.iter().find(|(own, ..)| *own == event);
        if let Some((_, common, _)) = common {
            said["hook_event_name"] = json!(common);
            if self.is_other(&said) {
                common_tool(&mut said);
                out.extend(only_checked(said));
                return out;
            }
        }
        if let Some(path) = said["transcript_path"].as_str().map(PathBuf::from)
            && self.session.as_ref().is_none_or(|(old, _)| *old != path)
        {
            self.session = Some((path, File::default()));
        }
        self.read(&mut out);
        let Some((_, common, _)) = common else {
            return out;
        };
        match *common {
            "UserPromptSubmit" | "Stop" => {
                self.open.clear();
                // Those that the user stopped never came back.
                let left = std::mem::take(&mut self.children);
                out.extend(
                    left.into_iter()
                        .map(|(id, kind)| child("SubagentStop", id, &kind)),
                );
                said["last_assistant_message"] = said["prompt_response"].take();
            }
            "PreToolUse" | "PostToolUse" => return self.tool(said, out),
            "Notification" if said["notification_type"] == "ToolPermission" => {
                said["notification_type"] = json!("permission_prompt");
                if !self.wish.is_empty() {
                    said["message"] = json!(self.wish);
                }
            }
            _ => {}
        }
        out.push(said);
        out
    }

    /// An agent can run Gemini again inside, and only a program that opens says that it starts up.
    /// What the user goes back to in the same window says nothing.
    fn is_other(&mut self, said: &Value) -> bool {
        let id = text(said, "session_id");
        if self.others.iter().any(|other| other == id) {
            return true;
        }
        let opens = matches!(text(said, "source"), "startup" | "resume");
        if said["hook_event_name"] == "SessionStart" && opens {
            if self.begun {
                self.others.push(id.into());
                return true;
            }
            self.begun = true;
        }
        false
    }

    fn tool(&mut self, mut said: Value, mut out: Vec<Value>) -> Vec<Value> {
        let asked = json!([said["tool_name"], said["tool_input"]]);
        let begins = said["hook_event_name"] == "PreToolUse";
        let launches = said["tool_name"] == "invoke_agent";
        let mut id = None;
        if begins {
            self.next += 1;
            id = Some(self.next);
            self.open.push((asked, self.next));
        } else if let Some(at) = self.open.iter().position(|(a, _)| *a == asked) {
            id = Some(self.open.remove(at).1);
        }
        // One that the user stopped still says that it ended.
        let Some(id) = id else {
            return out;
        };
        said["tool_use_id"] = json!(id.to_string());
        // It waits for the agents it launches, so what happens meanwhile is theirs.
        if let Some((id, kind)) = self.children.last().filter(|_| !launches) {
            said["agent_id"] = json!(format!("child-{id}"));
            said["agent_type"] = json!(kind);
        }
        let kind = text(&said["tool_input"], "agent_name").to_string();
        common_tool(&mut said);
        if begins {
            self.wish = wants(&said);
        }
        out.push(said);
        if launches {
            if begins {
                out.push(child("SubagentStart", id, &kind));
                self.children.push((id, kind));
            } else {
                self.children.retain(|(other, _)| *other != id);
                out.push(child("SubagentStop", id, &kind));
            }
        }
        out
    }

    fn read(&mut self, out: &mut Vec<Value>) {
        let Some((path, file)) = &mut self.session else {
            return;
        };
        let lines = file.more(path).unwrap_or_default();
        // Nobody tells it with a hook when the user stops it.
        let old = !std::mem::replace(&mut file.begun, true);
        let stopped = |l: &Value| l["type"] == "info" && l["content"] == "Request cancelled.";
        if !old && lines.iter().any(stopped) {
            self.open.clear();
            let left = std::mem::take(&mut self.children);
            out.extend(
                left.into_iter()
                    .map(|(id, kind)| child("SubagentStop", id, &kind)),
            );
            out.push(json!({ "hook_event_name": "Notification",
                             "notification_type": "idle_prompt" }));
        }
        let last = lines.iter().rev().find(|l| l["tokens"].is_object());
        let taken = last.and_then(|l| percent(&l["tokens"]["input"], &json!(ROOM)));
        if taken.is_some() && taken != self.usage.context_percent {
            self.usage.context_percent = taken;
            out.push(tells(self.usage));
        }
    }
}

fn child(event: &str, id: u64, kind: &str) -> Value {
    // It is made up here, so there is nobody to send it back to.
    json!({ "hook_event_name": event, "agent_id": format!("child-{id}"), "agent_type": kind,
            "alibi_over": true })
}

fn common_tool(said: &mut Value) {
    let tool = text(said, "tool_name").to_string();
    let common = match tool.as_str() {
        "run_shell_command" => "Bash",
        "write_file" => "Write",
        "replace" => "Edit",
        "read_file" | "read_many_files" | "list_directory" => "Read",
        "glob" => "Glob",
        "grep_search" | "search_file_content" => "Grep",
        "google_web_search" => "WebSearch",
        "web_fetch" => "WebFetch",
        "write_todos" => {
            let todos = said
                .pointer_mut("/tool_input/todos")
                .and_then(Value::as_array_mut);
            for todo in todos.into_iter().flatten().filter(|t| t.is_object()) {
                todo["content"] = todo["description"].take();
            }
            "TodoWrite"
        }
        "invoke_agent" if said["tool_input"].is_object() => {
            let input = &mut said["tool_input"];
            let first = text(input, "prompt").lines().next().unwrap_or_default();
            input["description"] = json!(first.chars().take(60).collect::<String>());
            input["subagent_type"] = input["agent_name"].take();
            "Task"
        }
        "" => return,
        _ => {
            if let Some(ours) = tool.strip_prefix("mcp_alibi_") {
                rename(said, &format!("mcp__alibi__{ours}"), &[]);
            }
            return;
        }
    };
    rename(said, common, &[]);
    if said["hook_event_name"] != "PostToolUse" {
        return;
    }
    let answer = said["tool_response"].take();
    let parts = answer["llmContent"].as_array().into_iter().flatten();
    let whole = parts.filter_map(|p| p["text"].as_str()).collect::<String>();
    let output = answer["llmContent"].as_str().unwrap_or(&whole);
    let fence = |line: &&str| !line.ends_with("untrusted_context>");
    let output = &output.lines().filter(fence).collect::<Vec<_>>().join("\n");
    if common == "Bash" {
        // Its own words after those of the command, and only when it did not end well.
        let after = output.lines().rev().take(6);
        let code = after
            .filter_map(|l| l.strip_prefix("Exit Code: "))
            .find_map(|c| c.trim().parse().ok());
        let unsure = ["Command moved to background", "Command was", "Signal: "];
        let unsure = output
            .lines()
            .any(|l| unsure.iter().any(|u| l.starts_with(u)));
        let code = code.or_else(|| (!unsure && answer["error"].is_null()).then_some(0));
        with_exit(
            said,
            code,
            output.strip_prefix("Output: ").unwrap_or(output),
        );
    } else if !answer["error"].is_null() {
        said["hook_event_name"] = json!("PostToolUseFailure");
        said["error"] = json!(output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_box_is_not_that_of_a_shell_nor_of_an_example_that_goes_on() {
        let rows = |first: &str| ["▀▀▀", first, "▄▄▄"].map(String::from);
        let example = " > Type your message or @path/to/file";
        assert_eq!(Gemini.box_text(&rows(example)).as_deref(), Some(""));
        let more = format!("{example} is what it says");
        assert_ne!(Gemini.box_text(&rows(&more)).as_deref(), Some(""));
        assert_eq!(Gemini.box_text(&rows(" ! dir")), None);
    }

    #[test]
    fn what_it_never_said_before_breaks_nothing() {
        let mut ears = Gemini.listen();
        for (tool, input) in [
            ("invoke_agent", json!("text")),
            ("write_todos", json!({ "todos": ["one"] })),
            ("write_todos", json!([])),
        ] {
            let said = json!({ "hook_event_name": "BeforeTool", "session_id": "s",
                               "tool_name": tool, "tool_input": input });
            assert!(!ears(said).is_empty());
        }
    }

    #[test]
    fn a_session_inside_is_only_checked() {
        let mut ears = Gemini.listen();
        let said = |event: &str, session: &str| {
            json!({ "hook_event_name": event, "session_id": session, "tool_name": "write_file",
                    "tool_input": { "file_path": "a" } })
        };
        let mut opens = said("SessionStart", "own");
        opens["source"] = json!("startup");
        assert_eq!(ears(opens.clone()).len(), 1);
        assert_eq!(ears(said("BeforeAgent", "own")).len(), 1);
        opens["session_id"] = json!("inside");
        assert!(ears(opens).is_empty());
        assert!(ears(said("BeforeAgent", "inside")).is_empty());
        let inside = ears(said("BeforeTool", "inside"));
        assert_eq!(
            (&inside[0]["tool_name"], &inside[0]["alibi_aside"]),
            (&json!("Write"), &json!(true))
        );
        assert!(ears(said("AfterAgent", "inside")).is_empty());
        assert_eq!(ears(said("AfterAgent", "own")).len(), 1);
        // The user can go to another one at any moment, and nobody says it.
        assert_eq!(ears(said("BeforeAgent", "own")).len(), 1);
        assert_eq!(ears(said("BeforeAgent", "later")).len(), 1);
    }

    #[test]
    fn its_words_are_the_common_ones() {
        let mut ears = Gemini.listen();
        let mut hear = |event: &str, more: Value| {
            let mut said = json!({ "hook_event_name": event, "session_id": "s" });
            for (key, value) in more.as_object().unwrap() {
                said[key] = value.clone();
            }
            ears(said).pop()
        };
        let run = json!({ "tool_name": "run_shell_command", "tool_input": { "command": "x" } });
        let one = hear("BeforeTool", run.clone()).unwrap();
        let two = hear("BeforeTool", run.clone()).unwrap();
        assert_ne!(one["tool_use_id"], two["tool_use_id"]);
        let ended = |said: &str| {
            let mut all = run.clone();
            all["tool_response"] = json!({ "llmContent": said });
            all
        };
        let good = hear("AfterTool", ended("Output: fine\nProcess Group PGID: 3")).unwrap();
        assert_eq!(good["tool_use_id"], one["tool_use_id"]);
        assert_eq!(good["hook_event_name"], "PostToolUse");
        let bad = hear("AfterTool", ended("Output: no\nExit Code: 4")).unwrap();
        assert_eq!(
            (
                &bad["tool_name"],
                bad["error"].as_str().unwrap().lines().next()
            ),
            (&json!("Bash"), Some("Exit code 4"))
        );
        let stop = hear("AfterAgent", json!({ "prompt_response": "Done." })).unwrap();
        assert_eq!(
            (&stop["hook_event_name"], &stop["last_assistant_message"]),
            (&json!("Stop"), &json!("Done."))
        );
        assert!(hear("AfterModel", json!({})).is_none());
    }

    #[test]
    fn what_happens_while_it_waits_is_of_the_agent_it_launched() {
        let mut ears = Gemini.listen();
        let mut hear = |event: &str, tool: &str, input: Value| {
            ears(json!({ "hook_event_name": event, "tool_name": tool, "tool_input": input }))
        };
        let agent = json!({ "agent_name": "explorer", "prompt": "Look around\nand tell" });
        let begun = hear("BeforeTool", "invoke_agent", agent.clone());
        assert_eq!(begun[0]["tool_name"], "Task");
        assert_eq!(begun[0]["tool_input"]["description"], "Look around");
        assert_eq!(begun[1]["hook_event_name"], "SubagentStart");
        let its = hear("BeforeTool", "list_directory", json!({}));
        assert_eq!(its[0]["agent_id"], begun[1]["agent_id"]);
        let ended = hear("AfterTool", "invoke_agent", agent);
        assert_eq!(ended[1]["hook_event_name"], "SubagentStop");
        let own = hear("BeforeTool", "list_directory", json!({}));
        assert!(own[0]["agent_id"].is_null());
    }

    #[test]
    fn its_box_is_not_what_was_asked_before() {
        let rows = |all: &str| all.lines().map(String::from).collect::<Vec<_>>();
        let asked = "▄▄▄▄\n > three things\n▀▀▀▀\n";
        let open = format!("{asked} ⠙ Thinking\n▄▄▄▄\n > and\n   more\n▀▀▀▀\n workspace");
        assert_eq!(Gemini.box_text(&rows(&open)).unwrap(), "and\nmore");
        let empty = "▄▄▄▄\n >   Type your message or @path/to/file\n▀▀▀▀\n workspace";
        assert_eq!(Gemini.box_text(&rows(empty)).unwrap(), "");
        let asks = format!("{asked}╭───\n│ ? Shell\n│ ● 1. Allow once\n╰───");
        assert_eq!(Gemini.box_text(&rows(&asks)), None);
    }

    #[test]
    fn its_hooks_do_nothing_outside_of_alibi() {
        let all = hooks();
        let all = all["hooks"].as_object().unwrap();
        assert_eq!(all.len(), EVENTS.len());
        for hook in all.values().flat_map(|e| e[0]["hooks"].as_array().unwrap()) {
            let line = hook["command"].as_str().unwrap();
            assert!(line.starts_with("if ($env:ALIBI_"), "{line}");
        }
    }
}
