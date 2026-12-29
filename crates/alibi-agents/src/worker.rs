//! Workers: agents that Alibi runs by itself, one turn at a time and without a terminal. They
//! are Codex, on the user's account or with a model on this computer. What Codex prints is
//! turned into Claude Code's hook payloads, so one translator understands both.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, SystemTime};

use alibi_core::{Block, against_command, against_file, against_text, written};
use serde_json::{Value, json};

use crate::process::Job;

const NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(NO_WINDOW);
    command
}

/// A program on this computer that serves models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Ollama,
    LmStudio,
}

impl Provider {
    const ALL: [Self; 2] = [Self::Ollama, Self::LmStudio];

    /// As Codex calls it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
        }
    }

    fn port(self) -> u16 {
        match self {
            Self::Ollama => 11434,
            Self::LmStudio => 1234,
        }
    }

    /// The models it has. `None` when it is not running.
    fn models(self) -> Option<Vec<String>> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port()));
        let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(400)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        stream
            .write_all(b"GET /v1/models HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .ok()?;
        let mut answer = Vec::new();
        // A server that keeps the connection open ends in a timeout, with the answer read.
        let _ = stream.take(1024 * 1024).read_to_end(&mut answer);
        let answer = String::from_utf8_lossy(&answer);
        let list: Value = serde_json::from_str(answer.get(answer.find('{')?..)?).ok()?;
        let names = list["data"].as_array()?.iter();
        Some(
            names
                .filter_map(|m| m["id"].as_str())
                .filter(|name| !name.contains("embed"))
                .map(String::from)
                .collect(),
        )
    }
}

/// A model on this computer: the one asked for, or the first there is.
pub fn local_model(wanted: Option<&str>) -> Result<(Provider, String), String> {
    let mut seen = Vec::new();
    for provider in Provider::ALL {
        for name in provider.models().unwrap_or_default() {
            let same = |w: &str| name == w || name.strip_suffix(":latest") == Some(w);
            if wanted.is_none_or(same) {
                return Ok((provider, name));
            }
            seen.push(name);
        }
    }
    Err(match (wanted, seen.is_empty()) {
        (Some(wanted), false) => format!(
            "There is no local model called {wanted}. There are: {}",
            seen.join(", ")
        ),
        _ => "No local model answers. Start Ollama or LM Studio with a model first".into(),
    })
}

/// A git worktree of its own, so two agents never edit the same files.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub folder: PathBuf,
    /// `None` when it shares the folder of whoever started it.
    pub branch: Option<String>,
}

/// Outside a git project, before its first commit, or in a folder that git does not have, the
/// folder is shared.
pub fn place(project: &Path, worktrees: &Path, name: &str) -> Result<Place, String> {
    let git = |args: &[&str]| {
        let mut command = quiet("git");
        command.arg("-C").arg(project).args(args);
        command
            .output()
            .map_err(|e| format!("could not run git: {e}"))
    };
    let shared = Place {
        folder: project.to_path_buf(),
        branch: None,
    };
    let inside = git(&["rev-parse", "--verify", "--show-prefix", "HEAD"]);
    let Some(inside) = inside.ok().filter(|o| o.status.success()) else {
        return Ok(shared);
    };
    let inside = String::from_utf8_lossy(&inside.stdout);
    let inside = inside.lines().next().unwrap_or_default().trim().to_string();
    // A copy only has what git has: a folder it does not know would not be there.
    let known = format!("HEAD:{}", inside.trim_end_matches('/'));
    if !git(&["cat-file", "-e", &known]).is_ok_and(|o| o.status.success()) {
        return Ok(shared);
    }
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(4)
        .map(String::from)
        .collect();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let slug = format!("{}-{}", words.join("-"), &id[..6]);
    let slug = slug.trim_start_matches('-');
    let (folder, branch) = (worktrees.join(slug), format!("alibi/{slug}"));
    let target = folder.display().to_string();
    let made = git(&["worktree", "add", "-q", "-b", &branch, &target, "HEAD"])?;
    if !made.status.success() {
        let why = String::from_utf8_lossy(&made.stderr);
        return Err(format!("git could not make a worktree: {}", why.trim()));
    }
    // Only to show it with its project, so it can also be without it.
    let deep = Path::new(&inside).components().count();
    if let Some(root) = project.ancestors().nth(deep) {
        let note = worktrees.join(format!("{slug}.from"));
        let _ = std::fs::write(note, root.display().to_string());
    }
    carry_over(project, &folder);
    Ok(Place {
        // A session opened in a part of the project stays in that part.
        folder: folder
            .join(inside.replace('/', "\\"))
            .components()
            .collect(),
        branch: Some(branch),
    })
}

/// Takes to a new worktree what git leaves out and the project needs, as the project itself says in
/// `.worktreeinclude`, the file Claude Code reads for the same. Only what git ignores.
fn carry_over(project: &Path, to: &Path) {
    let git = |folder: &Path, args: &[&str]| {
        let mut command = quiet("git");
        let out = command.arg("-C").arg(folder).args(args).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        out.status.success().then_some(text)
    };
    let Some(root) = git(project, &["rev-parse", "--show-toplevel"]) else {
        return;
    };
    let root = PathBuf::from(root.trim());
    if !root.join(".worktreeinclude").is_file() {
        return;
    }
    let list = |which: &str| git(&root, &["ls-files", "-o", "-i", "-z", which]).unwrap_or_default();
    let (wanted, ignored) = (
        list("--exclude-from=.worktreeinclude"),
        list("--exclude-standard"),
    );
    let ignored: std::collections::HashSet<&str> = ignored.split('\0').collect();
    for file in wanted
        .split('\0')
        .filter(|f| !f.is_empty() && ignored.contains(f))
    {
        let target = to.join(file);
        if let Some(folder) = target.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::copy(root.join(file), target);
    }
}

/// Called with the call's id and the command when a command starts.
pub type OnStart = Box<dyn Fn(&str, &str) + Send>;

pub struct Turn {
    pub prompt: String,
    /// The thread to go on with. `None` starts one.
    pub thread: Option<String>,
    pub model: Option<String>,
    /// `None` uses the account Codex is signed in with.
    pub provider: Option<Provider>,
    /// How long it thinks. Empty is what Codex does by itself.
    pub effort: String,
    /// What it may not do. Codex cannot be stopped in time, so it is looked at after the turn.
    pub blocks: Vec<Block>,
    /// The commit to compare with, when it was sent back. `None` is where the turn begins.
    pub since: Option<String>,
    pub folder: PathBuf,
    /// `McpServer::url`, the tools it uses to show its work.
    pub tools: Option<String>,
    pub on_start: OnStart,
}

/// One turn of a worker. Dropping it stops everything it started.
pub struct Worker {
    events: Receiver<Value>,
    job: Job,
}

impl Worker {
    pub fn start(turn: Turn) -> Result<Self, String> {
        let program =
            crate::find("codex").ok_or("Workers need Codex, and codex was not found in PATH")?;
        let mut command = quiet(program);
        // Codex keeps it inside its own sandbox; what that forbids fails instead of asking.
        command.args(["exec", "--json", "--skip-git-repo-check"]);
        command.args(["-s", "workspace-write", "-c", "approval_policy=\"never\""]);
        // Agents it starts by itself would be out of sight; Alibi's own workers are not.
        command.args(["--disable", "multi_agent"]);
        if turn.provider.is_some() {
            // A small model gets lost among dozens of tools it will not need.
            for extra in ["plugins", "apps", "computer_use", "browser_use", "goals"] {
                command.args(["--disable", extra]);
            }
        }
        if let Some(url) = &turn.tools {
            // Nobody is there to say yes, and these tools only talk to Alibi.
            for set in [
                format!("mcp_servers.alibi.url=\"{url}\""),
                "mcp_servers.alibi.default_tools_approval_mode=\"approve\"".into(),
                "mcp_servers.alibi.tool_timeout_sec=120".into(),
            ] {
                command.args(["-c", &set]);
            }
        }
        if let Some(provider) = turn.provider {
            command.args(["--oss", "--local-provider", provider.as_str()]);
        }
        if let Some(model) = &turn.model {
            command.args(["-m", model]);
        }
        if !turn.effort.is_empty() {
            let set = format!("model_reasoning_effort=\"{}\"", turn.effort);
            command.args(["-c", &set]);
        }
        if let Some(thread) = &turn.thread {
            command.args(["resume", thread]);
        }
        // The prompt goes through the input, so no quoting rule can change it.
        command.arg("-");
        command
            .current_dir(&turn.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start Codex: {e}"))?;
        let job = Job::new()?;
        if let Err(e) = job.take(child.as_raw_handle(), child.id()) {
            let _ = child.kill();
            return Err(e);
        }
        let (Some(mut input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("could not talk to Codex".into());
        };
        let prompt = turn.prompt.clone();
        std::thread::spawn(move || {
            let _ = input.write_all(prompt.as_bytes());
        });
        let complaint = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = errors.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        let (sender, events) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = Reader::new(&turn);
            let mut ended = false;
            let before = files(&turn.folder);
            let _ = sender.send(reader.hook("UserPromptSubmit", json!({ "prompt": turn.prompt })));
            let mut lines = BufReader::new(output);
            let mut line = Vec::new();
            while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let event: Value = serde_json::from_slice(&line).unwrap_or_default();
                line.clear();
                if event["type"] == "item.started" && event["item"]["type"] == "command_execution" {
                    let (call, command) = reader.call(&event["item"]);
                    (turn.on_start)(&call, &command);
                    reader.broke(against_command(&turn.blocks, &command));
                    reader.wrote.extend(written(&command));
                }
                if matches!(
                    event["type"].as_str(),
                    Some("turn.completed" | "turn.failed")
                ) {
                    ended = true;
                    reader.edits_since(&before, &turn.folder, &sender);
                    reader.look_at_files(&turn.blocks);
                    if let Some(hook) = reader.told_off() {
                        let _ = sender.send(hook);
                    }
                }
                for hook in reader.hooks(&event) {
                    let _ = sender.send(hook);
                }
            }
            let code = child.wait().ok().and_then(|s| s.code());
            if !ended {
                reader.edits_since(&before, &turn.folder, &sender);
                reader.look_at_files(&turn.blocks);
                if let Some(hook) = reader.told_off() {
                    let _ = sender.send(hook);
                }
                let said = complaint.join().unwrap_or_default();
                let why = last_complaint(&said).unwrap_or_else(|| match code {
                    Some(code) => format!("Codex ended with code {code}"),
                    None => "Codex was stopped".into(),
                });
                let _ = sender.send(reader.hook("StopFailure", json!({ "error": why })));
            }
        });
        Ok(Self { events, job })
    }

    /// Ends when the turn does.
    pub fn events(&self) -> &Receiver<Value> {
        &self.events
    }

    pub fn process_ids(&self) -> Vec<u32> {
        self.job.process_ids()
    }
}

/// The last line that is an error, without its time and module.
fn last_complaint(text: &str) -> Option<String> {
    let line = text
        .lines()
        .rfind(|l| l.to_lowercase().contains("error"))?
        .trim();
    let line = line.rsplit_once(" ERROR ").map_or(line, |(_, rest)| rest);
    Some(line.to_string())
}

type Files = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

/// What git sees in the folder, with size and time. Empty outside git.
fn files(folder: &Path) -> Files {
    let mut git = quiet("git");
    git.arg("-C").arg(folder);
    git.args(["ls-files", "-z", "-co", "--exclude-standard"]);
    let Some(out) = git.output().ok().filter(|o| o.status.success()) else {
        return Files::new();
    };
    out.stdout
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            let path = folder.join(String::from_utf8_lossy(name).replace('/', "\\"));
            let meta = path.metadata().ok()?;
            Some((path, (meta.len(), meta.modified().ok())))
        })
        .collect()
}

fn head_of(folder: &Path) -> Option<String> {
    let mut git = quiet("git");
    git.arg("-C").arg(folder).args(["rev-parse", "HEAD"]);
    let out = git.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Turns Codex's events into hook payloads.
struct Reader {
    folder: String,
    model: String,
    /// Codex counts its items again in every turn.
    turn: String,
    said: String,
    told: Vec<PathBuf>,
    /// The files its commands name as written.
    wrote: Vec<String>,
    /// The commit where the turn began.
    base: Option<String>,
    /// The blocks it went against.
    broken: Vec<Block>,
}

impl Reader {
    fn new(turn: &Turn) -> Self {
        Self {
            folder: turn.folder.display().to_string(),
            model: turn.model.clone().unwrap_or_default(),
            turn: uuid::Uuid::new_v4().simple().to_string(),
            said: String::new(),
            told: Vec::new(),
            wrote: Vec::new(),
            base: match &turn.since {
                Some(since) => Some(since.clone()),
                None if turn.blocks.is_empty() => None,
                None => head_of(&turn.folder),
            },
            broken: Vec::new(),
        }
    }

    fn hook(&self, name: &str, more: Value) -> Value {
        let mut hook = json!({ "hook_event_name": name, "cwd": self.folder });
        if let (Some(hook), Value::Object(more)) = (hook.as_object_mut(), more) {
            hook.extend(more);
        }
        hook
    }

    /// The id of a command and the command without the shell around it.
    fn call(&self, item: &Value) -> (String, String) {
        let id = item["id"].as_str().unwrap_or_default();
        let command = item["command"].as_str().unwrap_or_default();
        (format!("{}-{id}", self.turn), without_shell(command))
    }

    fn hooks(&mut self, event: &Value) -> Vec<Value> {
        let item = &event["item"];
        match (event["type"].as_str(), item["type"].as_str()) {
            (Some("thread.started"), _) => vec![self.hook(
                "SessionStart",
                json!({ "session_id": event["thread_id"], "model": self.model }),
            )],
            (Some("item.started"), Some("command_execution")) => {
                let (call, command) = self.call(item);
                vec![self.tool("PreToolUse", &call, "Bash", json!({ "command": command }))]
            }
            (Some("item.completed"), Some("command_execution")) => {
                let (call, command) = self.call(item);
                let output = item["aggregated_output"].as_str().unwrap_or_default();
                let code = item["exit_code"].as_i64();
                let (name, key, result) = match code {
                    Some(0) => ("PostToolUse", "tool_response", json!({ "stdout": output })),
                    Some(code) => (
                        "PostToolUseFailure",
                        "error",
                        json!(format!("Exit code {code}\n{output}")),
                    ),
                    // Codex or its sandbox refused it.
                    None => ("PostToolUseFailure", "error", json!(output)),
                };
                let mut hook = self.tool(name, &call, "Bash", json!({ "command": command }));
                hook[key] = result;
                vec![hook]
            }
            (Some("item.completed"), Some("file_change")) if item["status"] != "failed" => {
                let changes = item["changes"].as_array().cloned().unwrap_or_default();
                let paths = changes.iter().filter_map(|c| c["path"].as_str());
                paths.map(|path| self.edit(Path::new(path))).collect()
            }
            (Some("item.completed"), Some("mcp_tool_call" | "web_search")) => {
                let call = self.call(item).0;
                let tool = item["tool"].as_str().unwrap_or("WebSearch");
                let input = json!({ "query": item["query"] });
                vec![self.tool("PostToolUse", &call, tool, input)]
            }
            (Some("item.started" | "item.updated" | "item.completed"), Some("todo_list")) => {
                let todos = plan_of(item["items"].as_array().map_or(&[][..], Vec::as_slice));
                let call = self.call(item).0;
                vec![self.tool("PostToolUse", &call, "TodoWrite", json!({ "todos": todos }))]
            }
            (Some("item.completed"), Some("agent_message")) => {
                self.said = item["text"].as_str().unwrap_or_default().into();
                Vec::new()
            }
            (Some("turn.completed"), _) => {
                let said = std::mem::take(&mut self.said);
                vec![self.hook("Stop", json!({ "last_assistant_message": said }))]
            }
            (Some("turn.failed"), _) => {
                let why = &event["error"]["message"];
                vec![self.hook("StopFailure", json!({ "error": why }))]
            }
            _ => Vec::new(),
        }
    }

    fn tool(&self, hook: &str, call: &str, tool: &str, input: Value) -> Value {
        self.hook(
            hook,
            json!({ "tool_use_id": call, "tool_name": tool, "tool_input": input }),
        )
    }

    fn edit(&mut self, path: &Path) -> Value {
        let path = Path::new(&self.folder).join(path);
        self.told.push(path.clone());
        let call = uuid::Uuid::new_v4().simple().to_string();
        self.tool("PostToolUse", &call, "Edit", json!({ "file_path": path }))
    }

    fn broke(&mut self, found: Vec<&Block>) {
        for block in found {
            if self.broken.iter().all(|k| k.id != block.id) {
                self.broken.push(block.clone());
            }
        }
    }

    /// Whether a file is not what it was when the turn began. Without git nobody knows, and then
    /// it is what Codex says.
    fn is_other(&self, name: &str, path: &Path) -> bool {
        let Some(base) = &self.base else { return true };
        let git = |args: &[&str]| {
            let mut git = quiet("git");
            git.arg("-C")
                .arg(&self.folder)
                .args(args)
                .stderr(Stdio::null());
            git.stdout(Stdio::null()).status()
        };
        let there = format!("{base}:./{name}");
        match git(&["cat-file", "-e", &there]).is_ok_and(|s| s.success()) {
            true => !git(&["diff", "--quiet", base, "--", name]).is_ok_and(|s| s.success()),
            // It is new, or it was and is gone again.
            false => path.exists(),
        }
    }

    /// The files it changed, by their names and by what is new in them since the turn began.
    fn look_at_files(&mut self, blocks: &[Block]) {
        const MOST: u64 = 2 << 20;
        if blocks.is_empty() {
            return;
        }
        let root = Path::new(&self.folder);
        // Git does not tell of a file it ignores, and the command that wrote it does.
        let mut all = self.told.clone();
        for path in self.wrote.iter().map(|w| root.join(w)) {
            if path.is_file() && !all.contains(&path) {
                all.push(path);
            }
        }
        let plain = |p: &Path| p.display().to_string().replace('\\', "/");
        let home = format!("{}/", plain(root).trim_end_matches('/'));
        for path in all {
            let full = plain(&path);
            let inside = full
                .get(..home.len())
                .is_some_and(|h| h.eq_ignore_ascii_case(&home));
            let name = if inside { &full[home.len()..] } else { &full };
            let named = against_file(blocks, &self.folder, &full);
            let small = path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MOST);
            let new = small.then(|| std::fs::read_to_string(&path).ok()).flatten();
            let new = new.unwrap_or_default();
            // Without a name or a word to look for there is no need to ask git.
            if named.is_empty() && against_text(blocks, "", &new).is_empty()
                || !self.is_other(name, &path)
            {
                continue;
            }
            self.broke(named);
            // Without git nobody knows what was there before.
            let Some(base) = &self.base else { continue };
            let old = quiet("git")
                .arg("-C")
                .arg(&self.folder)
                .args(["show", &format!("{base}:./{name}")])
                .output();
            let old = old.ok().filter(|o| o.status.success());
            let old = old.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            self.broke(against_text(blocks, &old.unwrap_or_default(), &new));
        }
    }

    /// What it is told when it went against a block.
    fn told_off(&mut self) -> Option<Value> {
        let broken = std::mem::take(&mut self.broken);
        if broken.is_empty() {
            return None;
        }
        let what: Vec<String> = broken.iter().map(|b| format!("- {}", b.says())).collect();
        let reason = format!(
            "You did something the user blocked. Undo what you can without losing other work, do \
             it the way they say, and tell them what you could not undo:\n{}",
            what.join("\n")
        );
        Some(
            json!({ "hook_event_name": "AlibiBroke", "reason": reason, "blocks": broken, "since": self.base }),
        )
    }

    /// Many models change files with shell commands, which Codex reports only as commands.
    fn edits_since(&mut self, before: &Files, folder: &Path, out: &Sender<Value>) {
        let after = files(folder);
        let changed = after
            .iter()
            .filter(|(path, seen)| before.get(*path) != Some(seen))
            .map(|(path, _)| path);
        let gone = before.keys().filter(|path| !after.contains_key(*path));
        for path in changed.chain(gone) {
            if !self.told.contains(path) {
                let _ = out.send(self.edit(path));
            }
        }
    }
}

/// Codex only says which steps are done, so the first open one is the one under way.
fn plan_of(items: &[Value]) -> Vec<Value> {
    let done = |item: &Value| item["completed"] == true;
    let current = items.iter().position(|i| !done(i));
    let state = |at: usize, item: &Value| match done(item) {
        true => "completed",
        false if current == Some(at) => "in_progress",
        false => "pending",
    };
    let steps = items.iter().enumerate();
    steps
        .map(|(at, item)| json!({ "content": item["text"], "status": state(at, item) }))
        .collect()
}

/// `"C:\...\pwsh.exe" -Command 'npm test'` is `npm test`.
fn without_shell(command: &str) -> String {
    let Some((_, inner)) = [" -Command ", " -lc ", " -c "]
        .iter()
        .filter_map(|flag| command.split_once(flag))
        .min_by_key(|(shell, _)| shell.len())
        .filter(|(shell, _)| !shell.trim_matches('"').contains(['\n', ';', '&', '|']))
    else {
        return command.to_string();
    };
    let quoted = |mark: char| {
        inner
            .strip_prefix(mark)
            .and_then(|rest| rest.strip_suffix(mark))
    };
    if let Some(text) = quoted('\'') {
        return text.replace(r"'\''", "'");
    }
    let Some(text) = quoted('"') else {
        return inner.to_string();
    };
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next_if(|n| r#""\$`"#.contains(*n)).unwrap_or(c)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_captured_turn_reads_like_claude_code() {
        let turn = Turn {
            prompt: "Change a to 2 and run the tests".into(),
            thread: None,
            model: Some("tiny".into()),
            provider: Some(Provider::Ollama),
            effort: String::new(),
            since: None,
            blocks: Vec::new(),
            folder: "C:\\work".into(),
            tools: None,
            on_start: Box::new(|_, _| {}),
        };
        let mut reader = Reader::new(&turn);
        let hooks: Vec<Value> = include_str!("../tests/fixtures/codex.jsonl")
            .lines()
            .flat_map(|l| reader.hooks(&serde_json::from_str(l).unwrap()))
            .collect();
        let names: Vec<_> = hooks
            .iter()
            .map(|h| h["hook_event_name"].as_str().unwrap())
            .collect();
        assert_eq!(names[0], "SessionStart");
        assert_eq!(names.last(), Some(&"Stop"));
        let commands: Vec<_> = hooks
            .iter()
            .filter(|h| h["hook_event_name"] == "PreToolUse")
            .map(|h| h["tool_input"]["command"].as_str().unwrap())
            .collect();
        assert_eq!(
            commands,
            [
                "Get-Content a.js",
                "Set-Content a.js 'export const a = 2;'",
                "node --test"
            ]
        );
        assert_eq!(
            hooks.last().unwrap()["last_assistant_message"],
            "Changed a to 2."
        );
    }

    #[test]
    fn what_it_did_against_a_block_is_found_after_the_turn() {
        use alibi_core::What;
        let folder = std::env::temp_dir().join(format!("alibi-blocks-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=a", "-c", "user.email=a@a.test"];
            let done = quiet("git")
                .arg("-C")
                .arg(&folder)
                .args(who)
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        git(&["init", "-q"]);
        write("old.js", "it.only('was here')\n");
        write("new.js", "it('a')\n");
        git(&["add", "."]);
        git(&["commit", "-qm", "a"]);
        write("old.js", "it.only('was here')\nit('b')\n");
        let block = |id, what, has: &str| Block {
            id,
            what,
            has: has.into(),
            why: String::new(),
            on: true,
            proposed: false,
        };
        let turn = Turn {
            prompt: String::new(),
            thread: None,
            model: None,
            provider: None,
            effort: String::new(),
            since: None,
            blocks: vec![
                block(1, What::Text, "it.only("),
                block(2, What::File, "*.lock"),
                block(3, What::Command, "git push --force"),
            ],
            folder: folder.clone(),
            tools: None,
            on_start: Box::new(|_, _| {}),
        };
        let mut reader = Reader::new(&turn);
        let look = |reader: &mut Reader, names: &[&str]| {
            reader.told = names.iter().map(|n| folder.join(n)).collect();
            reader.look_at_files(&turn.blocks);
            reader
                .told_off()
                .map_or(0, |t| t["blocks"].as_array().unwrap().len())
        };
        // What was there before the turn is not its doing.
        assert_eq!(look(&mut reader, &["old.js"]), 0);
        // Undoing it as it was told is not doing it again.
        assert_eq!(look(&mut reader, &["a.lock"]), 0);
        // Git says nothing of a file it ignores.
        write(".gitignore", "b.lock\n");
        write("b.lock", "");
        reader.wrote = vec!["b.lock".into()];
        assert_eq!(look(&mut reader, &[]), 1);
        std::fs::remove_file(folder.join("b.lock")).unwrap();

        write("new.js", "it.only('a')\n");
        write("a.lock", "");
        // Even when it is in a commit already.
        git(&["add", "."]);
        git(&["commit", "-qm", "b"]);
        reader.told = vec![folder.join("new.js"), folder.join("a.lock")];
        reader.look_at_files(&turn.blocks);
        reader.broke(against_command(
            &turn.blocks,
            "git push origin main --force",
        ));
        let told = reader.told_off().unwrap();
        assert_eq!(told["blocks"].as_array().unwrap().len(), 3);
        assert!(reader.told_off().is_none(), "it is told once");
        // Sent back, it takes back what it had committed.
        git(&["revert", "--no-edit", "HEAD"]);
        let since = told["since"].as_str().map(str::to_string);
        let mut reader = Reader::new(&Turn {
            since,
            blocks: turn.blocks.clone(),
            folder: folder.clone(),
            prompt: String::new(),
            effort: String::new(),
            on_start: Box::new(|_, _| {}),
            ..turn
        });
        assert_eq!(look(&mut reader, &["new.js", "a.lock"]), 0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_failed_command_keeps_its_exit_code_and_a_refused_one_has_none() {
        let turn = Turn {
            prompt: String::new(),
            thread: None,
            model: None,
            provider: None,
            effort: String::new(),
            since: None,
            blocks: Vec::new(),
            folder: "C:\\work".into(),
            tools: None,
            on_start: Box::new(|_, _| {}),
        };
        let mut reader = Reader::new(&turn);
        let mut done = |code: Value| {
            let item = json!({ "id": "1", "type": "command_execution", "exit_code": code,
                "command": "/bin/bash -lc 'npm test'", "aggregated_output": "no" });
            reader
                .hooks(&json!({ "type": "item.completed", "item": item }))
                .remove(0)
        };
        assert_eq!(done(json!(1))["error"], "Exit code 1\nno");
        assert_eq!(done(Value::Null)["error"], "no");
        assert_eq!(done(json!(0))["tool_input"]["command"], "npm test");
    }
}
