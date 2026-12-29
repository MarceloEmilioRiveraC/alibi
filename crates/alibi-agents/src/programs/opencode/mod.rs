//! OpenCode. It takes settings for one launch in a variable: there go a plugin of ours, which says
//! what happens in the common language, and the tools of Alibi. What the user has stays.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use super::{
    Choices, HOOK, Hear, Plan, Program, Told, Wish, behind, only_checked, patch, rename, text,
    with_exit,
};

pub struct OpenCode;

const CONFIG: &str = "OPENCODE_CONFIG_CONTENT";
const BEGIN: &str = "ALIBI_BEGIN";

/// The two that people have. Version 2 is another program inside: it listens in another way, and
/// it shares one server among its windows unless it is told not to.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    One,
    Two,
}

impl Kind {
    /// It says so in a fraction of a second, and it is asked once for each installed file.
    fn of(program: &Path) -> Result<Self, String> {
        static KNOWN: Mutex<Option<HashMap<(PathBuf, SystemTime), Kind>>> = Mutex::new(None);
        let at = std::fs::metadata(program).and_then(|m| m.modified());
        let key = (program.to_path_buf(), at.unwrap_or(SystemTime::UNIX_EPOCH));
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let known = known.get_or_insert_default();
        if let Some(kind) = known.get(&key) {
            return Ok(*kind);
        }
        let kind = Self::said(&version(program)?)
            .ok_or("OpenCode did not say which version it is, so Alibi cannot follow it")?;
        known.insert(key, kind);
        Ok(kind)
    }

    fn said(version: &str) -> Option<Self> {
        let number = version.split_whitespace().last()?.trim_start_matches('v');
        let major: u32 = number.split('.').next()?.parse().ok()?;
        match major {
            0 => None,
            1 => Some(Kind::One),
            _ => Some(Kind::Two),
        }
    }
}

fn version(program: &Path) -> Result<String, String> {
    use std::process::Stdio;
    let failed = |e: std::io::Error| format!("Could not run {}: {e}", program.display());
    let mut asked = crate::process::quiet(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let began = Instant::now();
    while asked.try_wait().map_err(failed)?.is_none() {
        if began.elapsed() > Duration::from_secs(5) {
            let _ = asked.kill();
            return Err("OpenCode does not answer".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let said = asked.wait_with_output().map_err(failed)?.stdout;
    Ok(String::from_utf8_lossy(&said).into_owned())
}

fn address(path: &Path) -> String {
    let mut out = String::from("file:///");
    for byte in path.display().to_string().replace('\\', "/").bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte.into());
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Ours on top of what the user may have in the same variable.
fn config(
    kind: Kind,
    mut all: Value,
    plugin: &Path,
    tools: Option<&str>,
    rules: Option<&Path>,
) -> Value {
    if !all.is_object() {
        all = json!({});
    }
    if kind == Kind::Two {
        // It forgets a folder after an hour, and then nobody would take what Alibi sends.
        all["experimental"]["location_idle_timeout"] = json!(false);
    }
    let mut add = |list: &str, one: String| {
        let mut there = all[list].as_array().cloned().unwrap_or_default();
        there.push(json!(one));
        all[list] = there.into();
    };
    match kind {
        Kind::One => add("plugin", address(plugin)),
        Kind::Two => add("plugins", address(plugin)),
    }
    if let Some(rules) = rules {
        add(
            "instructions",
            rules.display().to_string().replace('\\', "/"),
        );
    }
    if let Some(url) = tools {
        let ours = json!({ "type": "remote", "url": url, "oauth": false });
        match kind {
            Kind::One => all["mcp"]["alibi"] = ours,
            Kind::Two => {
                all["mcp"]["servers"]["alibi"] = ours;
                // Its names stay the ones that the instructions of Alibi use.
                all["mcp"]["servers"]["alibi"]["codemode"] = json!(false);
            }
        }
    }
    all
}

impl Program for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn name(&self) -> &'static str {
        "OpenCode"
    }
    fn account(&self) -> &'static str {
        "OpenCode"
    }
    fn about(&self) -> &'static str {
        "In its own terminal, with the models you connected there. It has free ones too."
    }
    fn found(&self) -> Option<PathBuf> {
        let own = || {
            let home = PathBuf::from(std::env::var_os("USERPROFILE")?);
            Some(home.join(".opencode/bin/opencode.exe")).filter(|p| p.is_file())
        };
        // Both versions can be installed, and the file that was found says which one it opens.
        let inside = |found: &Path| match std::fs::read_to_string(found) {
            Ok(text) if text.contains("@opencode") => "@opencode/cli",
            _ => "opencode-ai",
        };
        crate::find("opencode")
            .map(|p| {
                let inside = inside(&p);
                behind(p, inside, "opencode.exe")
            })
            .or_else(own)
    }

    fn open(&self, wish: Wish) -> Result<Plan, String> {
        let program = self
            .found()
            .ok_or("OpenCode was not found on this computer")?;
        let kind = Kind::of(&program)?;
        let folder = wish.private.join("opencode");
        // Version 2 takes a folder and not a file.
        let (plugin, files) = match kind {
            Kind::One => {
                let file = folder.join("alibi.js");
                let text = include_str!("plugin.js").to_string();
                (file.clone(), vec![(file, text)])
            }
            Kind::Two => {
                let two = folder.join("two");
                let files = [
                    ("index.js", include_str!("two.js")),
                    ("tui.js", include_str!("window.js")),
                ];
                let files = files.map(|(name, text)| (two.join(name), text.to_string()));
                (two, files.into())
            }
        };
        let mut plan = Plan {
            program: program.display().to_string(),
            files,
            ..Plan::default()
        };
        let rules = (!wish.instructions.trim().is_empty()).then(|| {
            let id = uuid::Uuid::new_v4().simple();
            wish.private.join(format!("opencode/rules-{id}.md"))
        });
        if let Some(rules) = &rules {
            plan.files.push((rules.clone(), wish.instructions));
        }
        let own = std::env::var(CONFIG).ok();
        let own = own.and_then(|own| serde_json::from_str(&own).ok());
        let config = config(
            kind,
            own.unwrap_or_default(),
            &plugin,
            wish.tools,
            rules.as_deref(),
        );
        plan.session_id = wish.resume;
        match kind {
            Kind::One => {
                if let Some(id) = &plan.session_id {
                    plan.args.extend(["--session".into(), id.clone()]);
                }
                if let Some(model) = wish.model {
                    plan.arg("--model", model);
                }
                if let Some(prompt) = wish.prompt {
                    plan.args.push(format!("--prompt={prompt}"));
                }
            }
            Kind::Two => {
                // A server of its own: the shared one would not have what is said here.
                plan.args.push("--standalone".into());
                // Known from the start, so Alibi can write to it before the user does.
                let new = || format!("ses_{}", uuid::Uuid::new_v4().simple());
                let id = plan.session_id.get_or_insert_with(new).clone();
                plan.args.extend(["--session".into(), id.clone()]);
                let begin = json!({ "session": id, "model": wish.model, "prompt": wish.prompt });
                plan.env.push((BEGIN.into(), begin.to_string()));
            }
        }
        plan.env.push((HOOK.into(), wish.hooks.into()));
        plan.env.push((CONFIG.into(), config.to_string()));
        Ok(plan)
    }

    fn listen(&self) -> Hear {
        Box::new(hear)
    }
    fn told(&self) -> Told {
        Told::Asks
    }
    fn visits_as(&self) -> Choices {
        &[("OpenCode", "opencode")]
    }
    fn marks(&self, variable: &str) -> bool {
        // Those that it gives to what it runs, not those that the user can set.
        matches!(
            variable,
            "OPENCODE" | "OPENCODE_PID" | "OPENCODE_RUN_ID" | "OPENCODE_PROCESS_ROLE"
        )
    }
}

fn hear(mut said: Value) -> Vec<Value> {
    let tool = text(&said, "tool_name").to_string();
    // As version 1 says it, and as version 2 does.
    let file = ("filePath", "file_path");
    let path = ("path", "file_path");
    match tool.as_str() {
        "bash" | "shell" => {
            rename(&mut said, "Bash", &[]);
            if said["hook_event_name"] == "PostToolUse" {
                let answer = said["tool_response"].take();
                let code = answer["metadata"]["exit"].as_i64();
                with_exit(&mut said, code, text(&answer, "output"));
            }
        }
        "read" => rename(&mut said, "Read", &[file, path]),
        "list" => rename(&mut said, "Read", &[]),
        "write" => rename(&mut said, "Write", &[file, path]),
        // It can say where to leave the picture.
        "generate_image" | "generate_video" if said["tool_input"]["path"].is_string() => {
            rename(&mut said, "Write", &[path]);
        }
        "edit" => {
            let names = [
                file,
                path,
                ("oldString", "old_string"),
                ("newString", "new_string"),
            ];
            rename(&mut said, "Edit", &names);
        }
        "glob" => rename(&mut said, "Glob", &[]),
        "grep" => rename(&mut said, "Grep", &[]),
        "webfetch" => rename(&mut said, "WebFetch", &[]),
        "websearch" => rename(&mut said, "WebSearch", &[]),
        "skill" => rename(&mut said, "Skill", &[("name", "skill")]),
        "todowrite" => rename(&mut said, "TodoWrite", &[]),
        "task" | "subagent" => {
            rename(&mut said, "Task", &[("agent", "subagent_type")]);
            let about = said["tool_response"]["metadata"].take();
            let mut child = [&about["sessionId"], &about["sessionID"]].into_iter();
            if let Some(child) = child.find(|c| c.is_string()).cloned() {
                said["tool_response"] = json!({ "agentId": child });
            }
        }
        // It runs later and says nothing then, so its command is looked at now.
        "automation_create" | "automation_update"
            if said["hook_event_name"] == "PreToolUse"
                && said["tool_input"]["action"]["command"].is_string() =>
        {
            let mut later = said.clone();
            let command = later["tool_input"]["action"]["command"].take();
            later["tool_name"] = json!("Bash");
            later["tool_input"] = json!({ "command": command });
            return only_checked(later).into_iter().chain([said]).collect();
        }
        "apply_patch" | "patch" if said["hook_event_name"] != "PermissionRequest" => {
            let patch = text(&said["tool_input"], "patchText").to_string();
            return patch::split(said, &patch);
        }
        _ => {
            if let Some(ours) = tool.strip_prefix("alibi_") {
                rename(&mut said, &format!("mcp__alibi__{ours}"), &[]);
            }
        }
    }
    said.is_object().then_some(said).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_user_has_stays() {
        let own = json!({ "plugin": ["theirs"], "mcp": { "own": {} }, "model": "a/b" });
        let plugin = Path::new("C:\\a b\\alibi.js");
        let all = config(
            Kind::One,
            own,
            plugin,
            Some("http://127.0.0.1:1/mcp/t"),
            Some(Path::new("C:\\r.md")),
        );
        assert_eq!(
            all["plugin"],
            json!(["theirs", "file:///C:/a%20b/alibi.js"])
        );
        assert_eq!(all["mcp"].as_object().unwrap().len(), 2);
        assert_eq!(
            (&all["model"], &all["instructions"]),
            (&json!("a/b"), &json!(["C:/r.md"]))
        );
        assert!(config(Kind::One, json!("no"), plugin, None, None)["mcp"].is_null());
        let own = json!({ "plugins": ["theirs"], "mcp": { "servers": { "own": {} } } });
        let two = config(Kind::Two, own, Path::new("C:\\p"), Some("u"), None);
        assert_eq!(two["plugins"], json!(["theirs", "file:///C:/p"]));
        assert_eq!(two["mcp"]["servers"].as_object().unwrap().len(), 2);
        assert_eq!(two["mcp"]["servers"]["alibi"]["codemode"], false);
    }

    #[test]
    fn the_version_says_how_to_listen() {
        assert!(Kind::said("1.19.6\n") == Some(Kind::One));
        assert!(Kind::said("opencode v2.7.0\n") == Some(Kind::Two));
        assert!(Kind::said("0.0.0-dev-202611170722").is_none() && Kind::said("").is_none());
    }

    /// As version 1.19.6 says them.
    #[test]
    fn its_words_are_the_common_ones() {
        let tool = |event: &str, tool: &str, input: Value, answer: Value| {
            hear(
                json!({ "hook_event_name": event, "tool_name": tool, "tool_input": input,
                         "tool_use_id": "1", "cwd": "C:\\a", "tool_response": answer }),
            )
        };
        let run = |exit: Value| {
            let answer = json!({ "output": "x", "metadata": { "exit": exit } });
            tool("PostToolUse", "bash", json!({ "command": "x" }), answer).remove(0)
        };
        assert_eq!(run(json!(0))["tool_response"], json!({ "stdout": "x" }));
        assert_eq!(run(json!(1))["error"], "Exit code 1\nx");
        assert_eq!(
            run(Value::Null)["tool_response"]["returnCodeInterpretation"],
            "not told"
        );
        let edit = json!({ "filePath": "a", "oldString": "1", "newString": "2" });
        let edit = tool("PreToolUse", "edit", edit, Value::Null).remove(0);
        assert_eq!(
            (&edit["tool_name"], &edit["tool_input"]["new_string"]),
            (&json!("Edit"), &json!("2"))
        );
        let patch = json!({ "patchText": "*** Add File: a\n+1\n*** Delete File: b" });
        assert_eq!(
            tool("PreToolUse", "apply_patch", patch.clone(), Value::Null).len(),
            2
        );
        assert_eq!(
            tool("PermissionRequest", "apply_patch", patch, Value::Null).len(),
            1
        );
        // Version 2.7.0 has other names for the same.
        let write = json!({ "path": "a", "content": "x" });
        let write = tool("PreToolUse", "write", write, Value::Null).remove(0);
        assert_eq!(write["tool_input"]["file_path"], "a");
        let two = json!({ "patchText": "*** Update File: a\n-1\n+2" });
        let two = tool("PreToolUse", "patch", two, Value::Null).remove(0);
        assert_eq!(two["tool_name"], "Edit");
        let shell = json!({ "command": "git push" });
        let shell = tool("PreToolUse", "shell", shell, Value::Null).remove(0);
        assert_eq!(shell["tool_name"], "Bash");
        let ours = tool("PreToolUse", "alibi_show_work", json!({}), Value::Null).remove(0);
        assert_eq!(ours["tool_name"], "mcp__alibi__show_work");
        let child = json!({ "metadata": { "sessionId": "kid" } });
        assert_eq!(
            tool("PostToolUse", "task", json!({}), child)[0]["tool_response"]["agentId"],
            "kid"
        );
        assert!(hear(Value::Null).is_empty());
    }
}
