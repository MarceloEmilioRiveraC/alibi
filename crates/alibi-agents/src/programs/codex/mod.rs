//! Codex. The hooks go in the options of this launch, and Codex asks the user once whether it may
//! run them, with `/hooks`. It is an answer to the text of the hooks, so that text is always the
//! same and the address travels in a variable.
//!
//! A hook does not tell how a command ended, but Codex writes that down in the file of the session,
//! together with how much of the context is used.

pub mod alone;
mod limits;
mod transcript;

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Choices, EFFORTS, HARMLESS, HOOK, Hear, Limit, Plan, Program, Told, Wish, behind};

/// The workers, which Alibi runs without a terminal: `alone::Worker`.
pub const ALONE: &str = "codex";

pub struct Codex;

/// The app of OpenAI brings its own Codex, in a folder for each version and not in PATH.
fn of_the_app() -> Option<PathBuf> {
    let all = Path::new(&std::env::var_os("LOCALAPPDATA")?).join("OpenAI/Codex/bin");
    let versions = std::fs::read_dir(all).ok()?.flatten();
    let programs = versions.map(|v| v.path().join("codex.exe"));
    let newest = programs.filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)));
    newest.max().map(|(_, path)| path)
}

/// The events and how many seconds each may take.
fn hooks() -> [(&'static str, u64); 8] {
    [
        ("SessionStart", 5),
        ("UserPromptSubmit", 5),
        ("PreToolUse", 8),
        // Held until the user answers in Alibi. If Alibi goes away, the terminal asks.
        ("PermissionRequest", crate::receiver::HOLD.as_secs() + 10),
        ("PostToolUse", 5),
        ("SubagentStart", 5),
        ("SubagentStop", 8),
        ("Stop", 8),
    ]
}

impl Program for Codex {
    fn id(&self) -> &'static str {
        "codex-cli"
    }
    fn name(&self) -> &'static str {
        "Codex"
    }
    fn process(&self) -> &'static str {
        "codex"
    }
    fn account(&self) -> &'static str {
        "ChatGPT"
    }
    fn about(&self) -> &'static str {
        "In its own terminal, with your account. The first time it asks about 8 hooks: they are how Alibi sees what it does."
    }
    fn found(&self) -> Option<PathBuf> {
        // A script goes through `cmd`, which breaks the options with the hooks.
        let whole = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        let installed = crate::find("codex").map(|p| behind(p, "@openai", "codex.exe"));
        installed.filter(whole).or_else(of_the_app)
    }

    fn open(&self, wish: Wish) -> Result<Plan, String> {
        let program = self.found().ok_or("Codex was not found on this computer")?;
        let mut plan = Plan {
            program: program.display().to_string(),
            env: vec![(HOOK.into(), wish.hooks.into())],
            ..Plan::default()
        };
        if let Some(id) = &wish.resume {
            plan.args.extend(["resume".into(), id.clone()]);
        }
        let mut set = |name: &str, value: String| plan.arg("-c", format!("{name}={value}"));
        // Codex runs it with PowerShell or with `cmd`, as the computer is. Both understand this,
        // and it says nothing when Alibi is gone.
        let call = format!(
            "cmd /d /c \"curl.exe -s --connect-timeout 2 --data-binary @- %{HOOK}% || exit 0\""
        );
        for (event, seconds) in hooks() {
            let hook = json!(call).to_string();
            let hook = format!("{{type=\"command\",command={hook},timeout={seconds}}}");
            set(&format!("hooks.{event}"), format!("[{{hooks=[{hook}]}}]"));
        }
        if let Some(url) = wish.tools {
            set("mcp_servers.alibi.url", json!(url).to_string());
            set("mcp_servers.alibi.tool_timeout_sec", "120".into());
            for tool in HARMLESS {
                let name = format!("mcp_servers.alibi.tools.{tool}.approval_mode");
                set(&name, "\"approve\"".into());
            }
        }
        if !wish.effort.is_empty() {
            set("model_reasoning_effort", json!(wish.effort).to_string());
        }
        if !wish.instructions.trim().is_empty() {
            set(
                "developer_instructions",
                json!(wish.instructions).to_string(),
            );
        }
        if let Some(model) = wish.model {
            plan.arg("-m", model);
        }
        if let Some(prompt) = wish.prompt {
            plan.arg("--", prompt);
        }
        plan.session_id = wish.resume;
        Ok(plan)
    }

    fn efforts(&self) -> Choices {
        EFFORTS
    }
    fn listen(&self) -> Hear {
        let mut ears = transcript::Ears::default();
        Box::new(move |said| ears.hear(said))
    }

    fn told(&self) -> Told {
        Told::Typed
    }
    /// The last line that starts with its mark, and those below it until an empty one.
    fn box_text(&self, rows: &[String]) -> Option<String> {
        let at = rows.iter().rposition(|row| row.starts_with('\u{203a}'))?;
        let first = rows[at].strip_prefix('\u{203a}')?;
        // The same mark stands before what is chosen in a list, where Enter would answer.
        let choice = first
            .trim_start()
            .trim_start_matches(|c: char| c.is_ascii_digit());
        if choice.len() < first.trim_start().len() && choice.starts_with(". ") {
            return None;
        }
        let rest = rows[at + 1..].iter().map(String::as_str);
        let rest = rest.take_while(|row| !row.trim().is_empty());
        let lines: Vec<&str> = std::iter::once(first).chain(rest).map(str::trim).collect();
        Some(lines.join("\n"))
    }

    fn is_deaf(&self, screen: &str) -> Option<&'static str> {
        screen.contains("esc to interrupt").then_some(
            "Codex works without telling Alibi, so there are no steps and no blocks. Write /hooks \
             in its terminal and trust those of Alibi",
        )
    }

    fn limits(&self) -> Option<Vec<Limit>> {
        limits::ask(self.found()?)
    }
    fn limits_later(&self) -> bool {
        true
    }
    fn adds_tools(&self) -> Option<&'static [&'static str]> {
        Some(&["codex", "mcp", "add"])
    }
    fn visits_as(&self) -> Choices {
        &[("Codex", "codex-mcp-client")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_hooks_never_change_so_the_user_says_yes_once() {
        if Codex.found().is_none() {
            return;
        }
        let hooks = |url| {
            let plan = Codex.open(Wish {
                hooks: url,
                tools: Some(url),
                ..Wish::default()
            });
            let plan = plan.unwrap();
            assert_eq!(plan.env, [(HOOK.to_string(), url.to_string())]);
            let own = plan.args.into_iter().filter(|a| a.starts_with("hooks."));
            own.collect::<Vec<_>>()
        };
        let one = hooks("http://127.0.0.1:1/hook/a");
        assert_eq!((one.len(), &one), (8, &hooks("http://127.0.0.1:2/hook/b")));
    }

    #[test]
    fn the_box_is_the_last_mark() {
        let rows = |all: &[&str]| all.iter().map(|r| r.to_string()).collect::<Vec<_>>();
        let there = rows(&[
            "\u{203a} before",
            "",
            "\u{203a} now",
            "  and this",
            "",
            "  model",
        ]);
        assert_eq!(Codex.box_text(&there).as_deref(), Some("now\nand this"));
        assert_eq!(Codex.box_text(&rows(&["working"])), None);
        let asks = rows(&[
            "\u{203a} before",
            "",
            "\u{203a} 1. Yes, proceed (y)",
            "  2. No",
        ]);
        assert_eq!(Codex.box_text(&asks), None);
    }
}
