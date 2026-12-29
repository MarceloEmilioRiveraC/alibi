//! How Claude Code is started so that it reports to Alibi. Nothing in `~/.claude` is touched:
//! the hooks travel in a settings file of our own, passed for this launch only.

use std::path::PathBuf;

use serde_json::{Value, json};

pub struct ClaudeOptions {
    /// The session to continue. `None` starts a new one.
    pub resume: Option<String>,
    pub model: Option<String>,
    /// The name it has on the phone of the user, who can go on with it from there. It goes
    /// through the servers of Anthropic, so `None` keeps the session on this computer.
    pub phone: Option<String>,
    /// With the Chrome of the user, through the Claude extension.
    pub chrome: bool,
    /// How long it thinks. Empty is what Claude Code does by itself.
    pub effort: String,
    /// What the user wants every agent to know.
    pub instructions: String,
    /// `Receiver::url`.
    pub hook_url: String,
    /// A folder of Alibi's own.
    pub settings_dir: PathBuf,
    pub mcp_config: Option<PathBuf>,
    /// From `line::status_line`.
    pub status_line: Option<Value>,
}

#[derive(Debug)]
pub struct LaunchPlan {
    pub program: String,
    pub args: Vec<String>,
    pub settings_json: String,
    /// Where `args` expect `settings_json` to be.
    pub settings_path: PathBuf,
    pub session_id: String,
}

impl LaunchPlan {
    /// Call before starting the program.
    pub fn write_settings(&self) -> Result<(), String> {
        let path = &self.settings_path;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, &self.settings_json))
            .map_err(|e| format!("could not write {}: {e}", path.display()))
    }
}

pub fn claude(options: ClaudeOptions) -> LaunchPlan {
    let mut args = Vec::new();
    let mut arg = |name: &str, value: String| args.extend([name.to_string(), value]);
    let session_id = match options.resume {
        Some(id) => {
            arg("--resume", id.clone());
            id
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            arg("--session-id", id.clone());
            id
        }
    };
    if let Some(model) = options.model {
        arg("--model", model);
    }
    if let Some(name) = options.phone {
        // A name that begins like an option would be taken for one.
        let name = name.trim().trim_start_matches('-').trim();
        arg(
            "--remote-control",
            if name.is_empty() { "Alibi" } else { name }.into(),
        );
    }
    if !options.effort.is_empty() {
        arg("--effort", options.effort);
    }
    if !options.instructions.trim().is_empty() {
        arg("--append-system-prompt", options.instructions);
    }
    let settings_path = options.settings_dir.join(format!("{session_id}.json"));
    arg("--settings", settings_path.display().to_string());
    if let Some(config) = &options.mcp_config {
        arg("--mcp-config", config.display().to_string());
    }
    let mut settings = settings(&options.hook_url);
    if options.mcp_config.is_some() {
        // These only write down or read, so they need no question. Starting a worker or
        // telling it something does work, and Claude Code asks the user about it.
        let harmless = [
            "declare_claim",
            "attach_evidence",
            "show_work",
            "finish_report",
            "worker_status",
            "worker_result",
            "week_of_work",
            "suggest_block",
        ];
        settings["permissions"] =
            json!({ "allow": harmless.map(|tool| format!("mcp__alibi__{tool}")) });
    }
    if let Some(line) = options.status_line {
        settings["statusLine"] = line;
    }
    if options.chrome {
        args.push("--chrome".into());
    }
    let settings_json = settings.to_string();
    LaunchPlan {
        program: program(),
        args,
        settings_json,
        settings_path,
        session_id,
    }
}

/// npm's `claude.cmd` goes through `cmd.exe`, which mangles quotes and `&` in arguments, so the
/// executable behind it is preferred.
pub(crate) fn program() -> String {
    crate::find("claude")
        .and_then(|found| {
            let exe = found
                .parent()?
                .join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
            exe.is_file().then(|| exe.display().to_string())
        })
        .unwrap_or_else(|| "claude".into())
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
