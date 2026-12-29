//! Claude Code. The hooks travel in a settings file of our own, passed for this launch only, and
//! nothing in `~/.claude` is touched. Its words are the common language, so there is nothing to
//! translate but the status line.

mod elsewhere;
mod line;

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Choices, EFFORTS, HARMLESS, Hear, Plan, Program, Told, Wish, behind};
use crate::elsewhere::Elsewhere;

pub struct Claude;

impl Program for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn name(&self) -> &'static str {
        "Claude Code"
    }
    fn account(&self) -> &'static str {
        "Claude"
    }
    fn about(&self) -> &'static str {
        "In its own terminal, with your account. It can send work to workers and to local models."
    }
    fn found(&self) -> Option<PathBuf> {
        crate::find("claude").map(|p| behind(p, "@anthropic-ai/claude-code", "claude.exe"))
    }

    fn open(&self, wish: Wish) -> Result<Plan, String> {
        let program = self.found().map(|p| p.display().to_string());
        let mut plan = Plan {
            program: program.unwrap_or_else(|| "claude".into()),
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
        if let Some(name) = wish.phone {
            // A name that begins like an option would be taken for one.
            let name = name.trim().trim_start_matches('-').trim();
            plan.arg(
                "--remote-control",
                if name.is_empty() { "Alibi" } else { name },
            );
        }
        if !wish.effort.is_empty() {
            plan.arg("--effort", wish.effort);
        }
        if !wish.instructions.trim().is_empty() {
            plan.arg("--append-system-prompt", wish.instructions);
        }
        let mut settings = settings(wish.hooks);
        let path = wish.private.join(format!("{session_id}.json"));
        plan.arg("--settings", path.display().to_string());
        if let Some(url) = wish.tools {
            let tools = json!({ "mcpServers": { "alibi": { "type": "http", "url": url } } });
            let path = wish.private.join(format!("claims-{session_id}.json"));
            plan.arg("--mcp-config", path.display().to_string());
            plan.files.push((path, tools.to_string()));
            settings["permissions"] =
                json!({ "allow": HARMLESS.map(|tool| format!("mcp__alibi__{tool}")) });
        }
        let line = line::status_line(wish.hooks, &wish.folder, line::home().as_deref());
        if let Some(line) = line {
            settings["statusLine"] = line;
        }
        plan.files.push((path, settings.to_string()));
        if wish.chrome {
            plan.args.push("--chrome".into());
        }
        plan.args.extend(wish.extra);
        if let Some(prompt) = wish.prompt {
            plan.arg("--", prompt);
        }
        plan.session_id = Some(session_id);
        Ok(plan)
    }

    fn models(&self) -> Choices {
        &[
            ("Your default", ""),
            ("Opus", "opus"),
            ("Sonnet", "sonnet"),
            ("Haiku", "haiku"),
        ]
    }
    fn efforts(&self) -> Choices {
        EFFORTS
    }
    /// `claude-haiku-5-5` is Haiku 5.5.
    fn model_name(&self, id: &str) -> Option<String> {
        let rest = match id.strip_prefix("claude-") {
            Some(rest) => rest,
            None if ["haiku", "sonnet", "opus"].contains(&id) => id,
            None => return None,
        };
        let mut parts = rest.split('-');
        let family = parts.next().unwrap_or_default();
        let version: Vec<&str> = parts
            .take_while(|p| p.len() < 3 && p.parse::<u32>().is_ok())
            .collect();
        let first = family.chars().next().map(|c| c.to_ascii_uppercase());
        let family: String = first.into_iter().chain(family.chars().skip(1)).collect();
        Some(match version.is_empty() {
            true => family,
            false => format!("{family} {}", version.join(".")),
        })
    }
    fn phone(&self) -> Option<&'static str> {
        Some("Follow and answer it in the Claude app. It goes through Anthropic\u{2019}s servers")
    }
    fn phone_command(&self) -> Option<&'static str> {
        Some("/remote-control")
    }
    fn chrome(&self) -> Option<&'static str> {
        Some("It can use pages where you are signed in. Chrome needs the Claude extension")
    }

    fn listen(&self) -> Hear {
        Box::new(|said| match said["hook_event_name"] == "AlibiLine" {
            true => vec![line::heard(&said["said"])],
            false => vec![said],
        })
    }

    /// The box is the last thing between two lines, and starts with the mark of the prompt.
    fn told(&self) -> Told {
        Told::Typed
    }
    fn box_text(&self, rows: &[String]) -> Option<String> {
        let is_line = |row: &String| row.starts_with(&"\u{2500}".repeat(10));
        let end = rows.iter().rposition(is_line)?;
        let start = rows[..end].iter().rposition(is_line)?;
        let inside = rows.get(start + 1..end)?;
        let first = inside.first()?.strip_prefix('\u{276f}')?;
        let rest = inside[1..].iter().map(String::as_str);
        let lines: Vec<&str> = std::iter::once(first).chain(rest).map(str::trim).collect();
        Some(lines.join("\n"))
    }
    fn elsewhere(&self) -> Vec<Elsewhere> {
        self.found().and_then(elsewhere::list).unwrap_or_default()
    }
    fn limits_later(&self) -> bool {
        true
    }
    fn adds_tools(&self) -> Option<&'static [&'static str]> {
        Some(&["claude", "mcp", "add", "-s", "user"])
    }
    fn visits_as(&self) -> Choices {
        &[
            ("Claude Code", "claude-code"),
            ("Claude Desktop", "claude-ai"),
        ]
    }
    fn marks(&self, variable: &str) -> bool {
        variable.starts_with("CLAUDE")
    }
}

fn settings(url: &str) -> Value {
    // SessionStart cannot use an http hook. Without a shell, so it works with or without
    // Git Bash; curl.exe ships with Windows.
    let start = json!([{ "hooks": [{
        "type": "command",
        "command": "curl.exe",
        "args": ["-s", "-m", "2", "-o", "NUL", "-H", "Content-Type: application/json",
                 "--data-binary", "@-", url],
        "timeout": 5,
    }] }]);
    let http = json!([{ "hooks": [{ "type": "http", "url": url, "timeout": 2 }] }]);
    let mut hooks = serde_json::Map::new();
    hooks.insert("SessionStart".into(), start);
    for event in [
        "UserPromptSubmit",
        "PostToolUse",
        "PostToolUseFailure",
        "Notification",
        "SubagentStart",
        "StopFailure",
        "SessionEnd",
    ] {
        hooks.insert(event.into(), http.clone());
    }
    // Here Alibi may look at the files or the evidence before it answers.
    let slow = json!([{ "hooks": [{ "type": "http", "url": url, "timeout": 6 }] }]);
    for event in ["PreToolUse", "Stop", "SubagentStop"] {
        hooks.insert(event.into(), slow.clone());
    }
    // Held until the user answers in Alibi. If Alibi goes away, the terminal asks.
    let hold = crate::receiver::HOLD.as_secs() + 10;
    let held = json!([{ "hooks": [{ "type": "http", "url": url, "timeout": hold }] }]);
    hooks.insert("PermissionRequest".into(), held);
    // Without it the newer models keep no list of steps, and their plan could not be followed.
    json!({ "hooks": hooks, "env": { "CLAUDE_CODE_ENABLE_TODO_TOOLS": "1" } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(wish: Wish) -> Plan {
        Claude.open(wish).unwrap()
    }

    #[test]
    fn every_hook_is_in_the_settings_and_resume_keeps_the_id() {
        let plan = open(Wish {
            resume: Some("abc".into()),
            model: Some("haiku".into()),
            effort: "high".into(),
            instructions: " ".into(),
            hooks: "http://127.0.0.1:1/hook/t",
            private: "C:/alibi".into(),
            ..Wish::default()
        });
        let usual = ["--resume", "abc", "--model", "haiku", "--effort", "high"];
        assert_eq!(plan.args[..6], usual);
        // Only on this computer, unless the user said something else.
        assert!(!plan.args.contains(&"--remote-control".to_string()));
        // Nothing written is nothing said.
        assert!(!plan.args.contains(&"--append-system-prompt".to_string()));
        assert!(!plan.args.contains(&"--session-id".to_string()));
        let settings: Value = serde_json::from_str(&plan.files[0].1).unwrap();
        assert_eq!(settings["hooks"].as_object().unwrap().len(), 12);
        let start = &settings["hooks"]["SessionStart"][0]["hooks"][0];
        assert_eq!(start["type"], "command");
        assert!(settings["permissions"].is_null());
    }

    #[test]
    fn a_session_for_the_phone_has_its_name_there() {
        let named = |name: &str| {
            let plan = open(Wish {
                phone: Some(name.into()),
                ..Wish::default()
            });
            let at = plan.args.iter().position(|a| a == "--remote-control");
            plan.args[at.unwrap() + 1].clone()
        };
        assert_eq!(named("Cart"), "Cart");
        assert_eq!(named("--model"), "model");
        assert_eq!(named(" - "), "Alibi");
    }

    #[test]
    fn a_task_that_begins_like_an_option_is_still_a_task() {
        let plan = open(Wish {
            prompt: Some("--help me".into()),
            tools: Some("http://127.0.0.1:1/mcp/t"),
            extra: vec!["--verbose".into()],
            ..Wish::default()
        });
        assert!(
            plan.args
                .ends_with(&["--verbose", "--", "--help me"].map(String::from))
        );
        assert!(plan.files[0].1.contains("/mcp/t") && plan.files[1].1.contains("mcp__alibi__show"));
    }

    #[test]
    fn the_box_is_read_only_when_it_is_there() {
        let line = "\u{2500}".repeat(40);
        let screen = |inside: &[&str]| {
            let mut rows = vec!["\u{276f} an older message".to_string(), line.clone()];
            rows.extend(inside.iter().map(|r| r.to_string()));
            rows.extend([line.clone(), "  auto mode on".into()]);
            rows
        };
        let read = |inside: &[&str]| Claude.box_text(&screen(inside));
        assert_eq!(read(&["\u{276f}\u{a0}   "]).as_deref(), Some(""));
        assert_eq!(read(&["\u{276f} abc", "  "]).as_deref(), Some("abc\n"));
        // A new line and nothing else is a draft too.
        assert_eq!(read(&["\u{276f} ", "  "]).as_deref(), Some("\n"));
        assert_eq!(read(&["  Do you want to go on?", "\u{276f} 1. Yes"]), None);
        let menu = ["  Select model", "\u{276f} 7. Haiku", "  enter to save"];
        assert_eq!(Claude.box_text(&menu.map(Into::into)), None);
    }
}
