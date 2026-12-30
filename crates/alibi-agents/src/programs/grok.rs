//! Grok, from its documentation: nobody has tried this with an account yet.
//!
//! It only reads hooks from its own folder, so the user is asked first. Outside of Alibi they do
//! nothing. It takes no tools for one session, so what it does is seen but it cannot declare
//! anything to Alibi.

use std::path::{Path, PathBuf};

use alibi_core::Usage;
use serde_json::{Value, json};

use super::follow::{File, percent, tells};
use super::{
    Choices, EFFORTS, Hear, Own, Piece, Plan, Program, Told, Wish, behind, only_checked, patch,
    rename, text, wants, with_exit,
};

/// Of its own, so what runs inside another program does not speak to that session.
const HOOK: &str = "ALIBI_HOOK_GROK";

pub struct Grok;

fn home() -> Option<PathBuf> {
    let chosen = std::env::var_os("GROK_HOME").filter(|dir| !dir.is_empty());
    let usual = || Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".grok"));
    chosen.map(PathBuf::from).or_else(usual)
}

impl Program for Grok {
    fn id(&self) -> &'static str {
        "grok"
    }
    fn name(&self) -> &'static str {
        "Grok"
    }
    fn account(&self) -> &'static str {
        "Grok"
    }
    fn about(&self) -> &'static str {
        "In its own terminal, with your account. New here: tell us what does not work."
    }
    fn found(&self) -> Option<PathBuf> {
        // npm leaves a script in PATH and the program itself in the folder of Grok.
        let own = Some(home()?.join("bin/grok.exe")).filter(|p| p.is_file());
        let found = crate::find("grok").map(|p| behind(p, "@xai-official", "grok.exe"));
        let whole = |p: &PathBuf| p.extension().is_some_and(|e| e == "exe");
        found.clone().filter(whole).or(own).or(found)
    }

    fn open(&self, wish: Wish) -> Result<Plan, String> {
        let program = self.found().ok_or("Grok was not found on this computer")?;
        let mut plan = Plan {
            program: program.display().to_string(),
            env: vec![(HOOK.into(), wish.hooks.into())],
            ..Plan::default()
        };
        let session_id = match wish.resume {
            Some(id) => {
                plan.arg("--resume", &id);
                id
            }
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                plan.arg("--session-id", &id);
                id
            }
        };
        if let Some(model) = wish.model {
            plan.arg("--model", model);
        }
        if !wish.effort.is_empty() {
            plan.arg("--effort", wish.effort);
        }
        if !wish.instructions.trim().is_empty() {
            plan.arg("--rules", wish.instructions);
        }
        if let Some(prompt) = wish.prompt {
            plan.arg("--", prompt);
        }
        plan.session_id = Some(session_id);
        Ok(plan)
    }

    fn efforts(&self) -> Choices {
        EFFORTS
    }

    fn told(&self) -> Told {
        Told::Typed
    }

    fn answers_in_silence(&self) -> bool {
        true
    }

    fn box_text(&self, rows: &[String]) -> Option<String> {
        let begins = |mark: char| move |row: &String| row.trim_start().starts_with(mark);
        let end = rows.iter().rposition(begins('└'))?;
        let start = rows[..end].iter().rposition(begins('┌'))?;
        // What it proposes to write is not something the user wrote, and it can come after what
        // they did. Only then is there something to send.
        let hints = |words: &str| rows[end..].iter().any(|row| row.contains(words));
        if hints("accept suggestion") {
            return (!hints(":send") && !hints(":queue")).then(String::new);
        }
        let inside = rows[start + 1..end]
            .iter()
            .map(|row| row.trim().trim_matches('│'));
        let inside = inside.collect::<Vec<_>>();
        let first = inside.first()?.trim_start().strip_prefix('>')?;
        let rest = inside[1..].iter().copied();
        let words = std::iter::once(first).chain(rest).map(str::trim);
        Some(words.collect::<Vec<_>>().join("\n"))
    }

    fn shows_limits(&self) -> Option<&'static str> {
        Some("/usage")
    }

    fn piece(&self) -> Option<Piece> {
        let folder = home()?.join("hooks");
        let hook = |event: &str| {
            let seconds = if matches!(event, "Stop" | "SubagentStop") {
                10
            } else {
                8
            };
            // A file and not a line, so no shell has to understand it.
            let hook = json!({ "type": "command", "command": "alibi.cmd", "timeout": seconds });
            (event.to_string(), json!([{ "hooks": [hook] }]))
        };
        let events = [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "Notification",
            "SubagentStart",
            "SubagentStop",
            "Stop",
            "StopFailure",
            "StopCancelled",
            "SessionEnd",
        ];
        let hooks: serde_json::Map<_, _> = events.map(hook).into_iter().collect();
        let text = serde_json::to_string_pretty(&json!({ "hooks": hooks })).ok()?;
        let call = format!(
            "@rem Alibi reads what Grok does, only in the sessions that Alibi opens.\r\n\
             @if not defined {HOOK} exit /b 0\r\n\
             @curl.exe -s --connect-timeout 2 --data-binary @- \"%{HOOK}%\"\r\n\
             @exit /b 0\r\n"
        );
        Some(Piece {
            files: vec![
                (folder.join("alibi.cmd"), call),
                (folder.join("alibi.json"), text),
            ],
            register: None,
        })
    }

    fn listen(&self) -> Hear {
        // Its subagents, by the kind that their own hooks name.
        let mut children: Vec<(String, String)> = Vec::new();
        let mut wish = String::new();
        let mut written: Option<(PathBuf, File, Value)> = None;
        let mut before = None;
        let mut own = Own::default();
        Box::new(move |said| {
            let main = text(&said, "subagentType").is_empty();
            if main && own.is_other(&said) {
                let said = hear(said, &mut Vec::new());
                return whole(said).into_iter().filter_map(only_checked).collect();
            }
            if main
                && let Some(path) = said["transcript_path"].as_str().map(PathBuf::from)
                && written.as_ref().is_none_or(|(old, ..)| *old != path)
            {
                written = Some((path, File::default(), Value::Null));
            }
            let now = written
                .as_mut()
                .and_then(|(path, file, used)| context(path, file, used));
            let new = now.filter(|now| before.replace(*now) != Some(*now));
            let usage = new.map(|percent| {
                tells(Usage {
                    context_percent: Some(percent),
                    ..Usage::default()
                })
            });
            let mut said = hear(said, &mut children);
            if let Some(said) = &mut said {
                if text(said, "hook_event_name") == "PreToolUse" {
                    wish = wants(said);
                } else if text(said, "notification_type") == "permission_prompt" && !wish.is_empty()
                {
                    // Its own words do not say what for.
                    said["message"] = json!(wish);
                }
            }
            usage.into_iter().chain(whole(said)).collect()
        })
    }
}

/// One for each file of a patch.
fn whole(said: Option<Value>) -> Vec<Value> {
    match said {
        Some(said) if text(&said, "tool_name") == "apply_patch" => {
            let patch = text(&said["tool_input"], "patch").to_string();
            patch::split(said, &patch)
        }
        said => said.into_iter().collect(),
    }
}

/// How much is taken comes with each thing it does, and how much there is only after a turn.
fn context(path: &Path, file: &mut File, used: &mut Value) -> Option<f32> {
    let own = path.parent()?.file_name()?.to_str()?;
    for line in file.more(path).unwrap_or_default() {
        let said = &line["params"];
        if said["sessionId"] == own && said["_meta"]["totalTokens"].is_number() {
            *used = said["_meta"]["totalTokens"].clone();
        }
    }
    used.as_u64()?;
    let all = std::fs::read(path.with_file_name("signals.json")).ok()?;
    let all: Value = serde_json::from_slice(&all).ok()?;
    percent(used, &all["contextWindowTokens"])
}

fn hear(mut said: Value, children: &mut Vec<(String, String)>) -> Option<Value> {
    let kind = text(&said, "subagentType").to_string();
    let (event, session) = (
        text(&said, "hook_event_name").to_string(),
        text(&said, "session_id").to_string(),
    );
    if !kind.is_empty() {
        let named = text(&said, "subagentId");
        let id = if named.is_empty() {
            let own = children.iter().rev();
            let mut own = own.filter(|(id, of)| *id == session || *of == kind);
            own.next().map_or(session, |(id, _)| id.clone())
        } else {
            named.to_string()
        };
        match event.as_str() {
            "SubagentStart" => children.push((id.clone(), kind.clone())),
            // It begins and ends with its own two, and these would be of the session.
            "SessionStart" | "UserPromptSubmit" | "SessionEnd" | "StopCancelled"
            | "StopFailure" => return None,
            _ => {}
        }
        said["agent_id"] = json!(id);
        said["agent_type"] = json!(kind);
    }
    for (own, common) in [
        ("lastAssistantMessage", "last_assistant_message"),
        ("backgroundTasks", "background_tasks"),
        ("notificationType", "notification_type"),
        ("modelId", "model"),
    ] {
        if !said[own].is_null() {
            said[common] = said[own].take();
        }
    }
    match event.as_str() {
        // It also says it when the session closes, and nothing was finished then.
        "Stop" if !matches!(text(&said, "reason"), "" | "end_turn") => return None,
        "StopCancelled" => {
            said["hook_event_name"] = json!("Notification");
            said["notification_type"] = json!("idle_prompt");
        }
        _ => {}
    }
    match text(&said, "tool_name").to_string().as_str() {
        "run_terminal_command" | "run_terminal_cmd" | "bash" => {
            rename(&mut said, "Bash", &[]);
            if event == "PostToolUse" {
                let answer = said["tool_response"].take();
                let code = answer["exit_code"].as_i64();
                let output = text(&answer, "output_for_prompt");
                let own = output
                    .split_once('\n')
                    .filter(|(l, _)| l.starts_with("exit: "));
                with_exit(&mut said, code, own.map_or(output, |(_, rest)| rest));
            }
        }
        // A file that was not there has nothing to replace.
        "search_replace" if text(&said["tool_input"], "old_string").is_empty() => {
            rename(&mut said, "Write", &[("new_string", "content")]);
        }
        "search_replace" => rename(&mut said, "Edit", &[]),
        // It has other sets of tools, which the user can choose.
        "hashline_edit" => {
            let input = &mut said["tool_input"];
            // The model sometimes writes the list as text.
            let read = input["edits"]
                .as_str()
                .and_then(|e| serde_json::from_str(e).ok());
            let edits: Value = read.unwrap_or_else(|| input["edits"].clone());
            let all = edits.as_array().cloned().unwrap_or_else(|| vec![edits]);
            let new: Vec<_> = all.iter().filter_map(|e| e["content"].as_str()).collect();
            if input.is_object() {
                input["old_string"] = json!("");
                input["new_string"] = json!(new.join("\n"));
            }
            rename(&mut said, "Edit", &[]);
        }
        "edit" | "edit_file" => {
            let names = [
                ("target_file", "file_path"),
                ("filePath", "file_path"),
                ("path", "file_path"),
                ("oldString", "old_string"),
                ("newString", "new_string"),
            ];
            rename(&mut said, "Edit", &names);
        }
        "write" | "write_file" => {
            let names = [
                ("target_file", "file_path"),
                ("filePath", "file_path"),
                ("path", "file_path"),
                ("contents", "content"),
            ];
            rename(&mut said, "Write", &names);
        }
        "read_file" => rename(&mut said, "Read", &[("target_file", "file_path")]),
        "grep" => rename(&mut said, "Grep", &[]),
        "list_dir" => rename(&mut said, "Glob", &[("target_directory", "path")]),
        "web_search" => rename(&mut said, "WebSearch", &[]),
        "web_fetch" => rename(&mut said, "WebFetch", &[]),
        "todo_write" => rename(&mut said, "TodoWrite", &[]),
        "spawn_subagent" => rename(&mut said, "Task", &[]),
        other => {
            if let Some((server, tool)) = other.split_once("__")
                && server != "mcp"
            {
                rename(&mut said, &format!("mcp__{server}__{tool}"), &[]);
            }
        }
    }
    said.is_object().then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hear_all(all: &[Value]) -> Vec<Value> {
        let mut ears = Grok.listen();
        all.iter().flat_map(|said| ears(said.clone())).collect()
    }

    #[test]
    fn the_user_takes_the_session_back_from_one_that_an_agent_left() {
        let mut ears = Grok.listen();
        let mut hear = |event: &str, session: &str| {
            let said = json!({ "hook_event_name": event, "session_id": session });
            ears(said).len()
        };
        assert_eq!(hear("UserPromptSubmit", "own"), 1);
        assert_eq!(hear("UserPromptSubmit", "inside"), 0);
        assert_eq!(hear("Stop", "own"), 1);
        // It goes on by itself, and is closed in the middle.
        hear("UserPromptSubmit", "inside");
        assert_eq!(hear("UserPromptSubmit", "own"), 1);
        assert_eq!(hear("Stop", "own"), 1);
    }

    #[test]
    fn its_other_tools_are_checked_too() {
        let before = |tool: &str, input: Value| {
            hear_all(
                &[json!({ "hook_event_name": "PreToolUse", "session_id": "s",
                               "cwd": "C:\\a", "tool_name": tool, "tool_input": input })],
            )
        };
        let edits = json!([{ "op": "write", "content": "x" }]);
        for edits in [edits.clone(), json!(edits.to_string())] {
            let said = before("hashline_edit", json!({ "file_path": "a", "edits": edits }));
            assert_eq!(said[0]["tool_name"], "Edit");
            assert_eq!(said[0]["tool_input"]["new_string"], "x");
        }
        let said = before("write", json!({ "filePath": "a", "content": "x" }));
        assert_eq!(said[0]["tool_name"], "Write");
        assert_eq!(said[0]["tool_input"]["file_path"], "a");
        let patch = json!({ "patch": "*** Add File: a\n+1\n*** Delete File: b" });
        assert_eq!(before("apply_patch", patch).len(), 2);
        let failed = json!({ "hook_event_name": "PostToolUse", "session_id": "s", "tool_name": "bash",
                             "tool_input": { "command": "x" },
                             "tool_response": { "exit_code": 101, "output_for_prompt": "no" } });
        assert_eq!(
            hear_all(&[failed])[0]["hook_event_name"],
            "PostToolUseFailure"
        );
        assert_eq!(before("hashline_edit", json!("no")).len(), 1);
    }

    /// As its source writes them: its own names, and those of Claude Code beside some.
    #[test]
    fn its_words_are_the_common_ones() {
        let tool = |event: &str, tool: &str, input: Value, more: Value| {
            let mut said = json!({ "hook_event_name": event, "session_id": "s", "cwd": "C:\\a",
                                   "tool_name": tool, "toolName": tool, "tool_input": input,
                                   "tool_use_id": "1" });
            for (key, value) in more.as_object().unwrap() {
                said[key] = value.clone();
            }
            said
        };
        let ran = json!({ "tool_response": { "type": "Bash", "exit_code": 2,
                                             "output_for_prompt": "exit: 2\nno" } });
        let replace = json!({ "file_path": "a", "old_string": "", "new_string": "x" });
        let heard = hear_all(&[
            tool(
                "PostToolUse",
                "run_terminal_command",
                json!({ "command": "x" }),
                ran,
            ),
            tool("PreToolUse", "search_replace", replace, json!({})),
            json!({ "hook_event_name": "SubagentStart", "session_id": "s",
                    "subagentId": "kid", "subagentType": "explore" }),
            tool(
                "PreToolUse",
                "read_file",
                json!({}),
                json!({ "subagentType": "explore",
                                                              "session_id": "other" }),
            ),
            json!({ "hook_event_name": "UserPromptSubmit", "session_id": "other",
                    "subagentType": "explore", "prompt": "of the agent" }),
            json!({ "hook_event_name": "Notification", "notificationType": "permission_prompt",
                    "message": "Tool permission requested" }),
            json!({ "hook_event_name": "Stop", "reason": "shutdown" }),
            json!({ "hook_event_name": "Stop", "reason": "end_turn", "lastAssistantMessage": "ok" }),
            json!({ "hook_event_name": "StopCancelled", "reason": "user_interrupt" }),
        ]);
        assert_eq!(heard[0]["hook_event_name"], "PostToolUseFailure");
        assert_eq!(
            (&heard[0]["tool_name"], &heard[0]["error"]),
            (&json!("Bash"), &json!("Exit code 2\nno"))
        );
        assert_eq!(
            (&heard[1]["tool_name"], &heard[1]["tool_input"]["content"]),
            (&json!("Write"), &json!("x"))
        );
        assert_eq!(heard[3]["agent_id"], "kid");
        assert_eq!(
            (heard.len(), &heard[5]["last_assistant_message"]),
            (7, &json!("ok"))
        );
        assert_eq!(heard[4]["message"], "It asks to use Read");
        assert_eq!(heard[6]["notification_type"], "idle_prompt");
    }

    #[test]
    fn its_box_is_the_one_with_edges() {
        let rows = |all: &str| all.lines().map(String::from).collect::<Vec<_>>();
        let open = " > asked before\n  ┌────┐\n  │ > and  │\n  │   more │\n  └── Grok ─┘\n Tab";
        assert_eq!(Grok.box_text(&rows(open)).unwrap(), "and\nmore");
        let proposes = open.replace("Tab", "Tab/→:accept suggestion");
        assert_eq!(Grok.box_text(&rows(&proposes)).unwrap(), "");
        let after_words = open.replace("Tab", "Enter:send  Tab/→:accept suggestion");
        assert_eq!(Grok.box_text(&rows(&after_words)), None);
        let asks = "│\n│  >  Fail\n│  3 (•) Yes, proceed\n│";
        assert_eq!(Grok.box_text(&rows(asks)), None);
    }

    #[test]
    fn its_context_waits_until_it_says_how_much_there_is() {
        let folder = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&folder).unwrap();
        let own = folder.file_name().unwrap().to_str().unwrap();
        let line = |id: &str, n: u64| {
            json!({ "params": { "sessionId": id, "_meta": { "totalTokens": n } } }).to_string()
        };
        let path = folder.join("updates.jsonl");
        let all = [line(own, 21_000), line("a child", 50_000), String::new()];
        std::fs::write(&path, all.join("\n")).unwrap();
        let (mut file, mut used) = (File::default(), Value::Null);
        assert_eq!(context(&path, &mut file, &mut used), None);
        let room = json!({ "contextWindowTokens": 100_000 }).to_string();
        std::fs::write(folder.join("signals.json"), room).unwrap();
        assert_eq!(context(&path, &mut file, &mut used), Some(21.));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn its_files_do_nothing_outside_of_alibi() {
        let piece = Grok.piece().unwrap();
        let (script, hooks) = (&piece.files[0].1, &piece.files[1].1);
        assert!(script.contains("if not defined ALIBI_HOOK_GROK exit /b 0"));
        let hooks: Value = serde_json::from_str(hooks).unwrap();
        assert_eq!(hooks["hooks"].as_object().unwrap().len(), 12);
    }
}
