//! Claude Code tells the program of its status line how much of the context and of the limits is
//! used, and what the session costs. Alibi listens there. Whoever has a status line of their own
//! keeps it: it runs as always, with the same words.

use std::path::{Path, PathBuf};

use alibi_core::Usage;
use serde_json::{Value, json};

/// The status line of the user, from the same files and in the same order as Claude Code.
fn own(root: &Path, home: &Path) -> Option<Value> {
    let files = [
        root.join(".claude/settings.local.json"),
        root.join(".claude/settings.json"),
        home.join("settings.json"),
    ];
    let found = files.iter().find_map(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        let mut all: Value = serde_json::from_str(&text).ok()?;
        Some(all["statusLine"].take()).filter(|line| !line.is_null())
    });
    found.filter(|line| line["command"].is_string())
}

/// Where Claude Code keeps what the user chose.
pub fn home() -> Option<PathBuf> {
    let chosen = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty());
    chosen
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".claude")))
}

/// Claude Code runs it with Git Bash if it finds it, and else with PowerShell.
fn has_bash() -> bool {
    let named = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    named
        .or_else(alibi_evidence::git_bash)
        .is_some_and(|bash| bash.is_file())
}

/// What goes in the settings of a launch. `None` leaves the user's own alone, when there is no way
/// to run both.
pub fn status_line(url: &str, root: &Path, home: Option<&Path>) -> Option<Value> {
    join(url, home.and_then(|home| own(root, home)), has_bash())
}

fn join(url: &str, own: Option<Value>, bash: bool) -> Option<Value> {
    // Both shells read this the same way. It prints nothing, so there is no line.
    let tell = format!(
        "curl.exe -s -m 1 -o NUL -H \"Content-Type: application/json\" --data-binary \"@-\" \"{url}/line\""
    );
    let Some(mut line) = own else {
        return Some(json!({ "type": "command", "command": tell }));
    };
    if !bash {
        return None;
    }
    let mine = line["command"].as_str()?;
    line["command"] = json!(format!(
        "said=$(cat)\nprintf '%s' \"$said\" | {tell}\nprintf '%s' \"$said\" | (\n{mine}\n)"
    ));
    Some(line)
}

/// What its status line was told, in the common language.
pub fn heard(said: &Value) -> Value {
    json!({ "hook_event_name": "AlibiUsage", "usage": usage(said), "pr": said["pr"] })
}

/// What Claude Code said, in our own words. What it leaves out stays unknown.
fn usage(said: &Value) -> Usage {
    let number = |value: &Value| value.as_f64().map(|n| n as f32);
    let resets = |value: &Value| value.as_f64().map(|s| (s * 1000.) as i64);
    let limits = &said["rate_limits"];
    Usage {
        context_percent: number(&said["context_window"]["used_percentage"]),
        cost_usd: number(&said["cost"]["total_cost_usd"]),
        five_hour_percent: number(&limits["five_hour"]["used_percentage"]),
        five_hour_resets: resets(&limits["five_hour"]["resets_at"]),
        seven_day_percent: number(&limits["seven_day"]["used_percentage"]),
        seven_day_resets: resets(&limits["seven_day"]["resets_at"]),
        at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_their_own_still_runs_and_hears_the_same() {
        let own = json!({ "type": "command", "command": "cat # mine", "padding": 2 });
        let both = join("http://127.0.0.1:9/hook/x", Some(own.clone()), true).unwrap();
        assert_eq!(both["padding"], 2);
        let command = both["command"].as_str().unwrap();
        // A comment at the end of theirs must not swallow what closes it.
        assert!(command.ends_with("(\ncat # mine\n)"), "{command}");
        assert_eq!(join("http://127.0.0.1:9/hook/x", Some(own), false), None);
        let alone = join("http://127.0.0.1:9/hook/x", None, false).unwrap();
        assert!(alone["command"].as_str().unwrap().contains("/hook/x/line"));
    }

    #[test]
    fn the_nearest_settings_win() {
        let dir = std::env::temp_dir().join(format!("alibi-line-{}", std::process::id()));
        let (root, home) = (dir.join("project"), dir.join("home"));
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(own(&root, &home), None);
        let line = |command: &str| json!({ "statusLine": { "command": command } }).to_string();
        std::fs::write(home.join("settings.json"), line("mine")).unwrap();
        assert_eq!(own(&root, &home).unwrap()["command"], "mine");
        std::fs::write(root.join(".claude/settings.json"), line("theirs")).unwrap();
        assert_eq!(own(&root, &home).unwrap()["command"], "theirs");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_missing_stays_unknown() {
        let said = json!({
            "context_window": { "used_percentage": null },
            "cost": { "total_cost_usd": 0.25 },
            "rate_limits": { "five_hour": { "used_percentage": 81.5, "resets_at": 1_800_000_000 } },
        });
        let heard = usage(&said);
        assert_eq!(
            (heard.context_percent, heard.seven_day_percent),
            (None, None)
        );
        assert_eq!(
            (heard.cost_usd, heard.five_hour_percent),
            (Some(0.25), Some(81.5))
        );
        assert_eq!(heard.five_hour_resets, Some(1_800_000_000_000));
    }
}
