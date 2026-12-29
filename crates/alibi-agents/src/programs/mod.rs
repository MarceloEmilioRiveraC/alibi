//! The programs that Alibi opens, each in its own terminal and with everything it can do. One
//! folder or file for each, and nothing outside of it knows how that program works: the rest asks
//! here what it is called and what it can do. A test looks after that.
//!
//! To add one, write its `Program` and put it in `ALL`.
//!
//! The common language is the one of the hooks of Claude Code, which Codex and Grok speak almost
//! word for word: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`,
//! `PostToolUseFailure`, `PermissionRequest`, `Notification`, `SubagentStart`, `SubagentStop`,
//! `Stop`, `StopFailure` and `SessionEnd`, with the tools `Bash`, `Read`, `Edit`, `Write`, `Task`
//! and `TodoWrite`. Alibi adds `AlibiUsage`, with a `Usage` in `usage`.

use std::path::{Path, PathBuf};

use alibi_core::Millis;
use serde_json::{Value, json};

use crate::elsewhere::Elsewhere;

pub mod claude;
pub mod codex;
mod follow;
pub mod gemini;
pub mod grok;
pub mod opencode;
pub(crate) mod patch;

/// In the order people see them.
const ALL: [&dyn Program; 5] = [
    &claude::Claude,
    &codex::Codex,
    &opencode::OpenCode,
    &grok::Grok,
    &gemini::Gemini,
];

pub fn all() -> impl Iterator<Item = &'static dyn Program> {
    ALL.into_iter()
}

pub fn of(id: &str) -> Option<&'static dyn Program> {
    all().find(|p| p.id() == id)
}

/// The one that Alibi began with. Whatever says no other is about it.
pub fn first() -> &'static dyn Program {
    ALL[0]
}

/// Those that are on this computer. It looks at the disk.
pub fn installed() -> Vec<&'static str> {
    let there = all().filter(|p| p.found().is_some());
    there.map(|p| p.id()).collect()
}

/// Those that Alibi did not start, from every program that tells.
pub fn elsewhere() -> Vec<Elsewhere> {
    all().flat_map(|p| p.elsewhere()).collect()
}

/// The variable that tells a hook where Alibi listens.
pub(crate) const HOOK: &str = "ALIBI_HOOK";

pub use codex::alone::{Provider, Turn, Worker, local_model};

/// The kind of a worker: Alibi runs it one turn at a time, without a terminal.
pub const WORKER: &str = codex::ALONE;

pub fn is_alone(kind: &str) -> bool {
    kind == codex::ALONE
}

/// What people call the program an agent runs in.
pub fn name(kind: &str) -> &str {
    let alone = || is_alone(kind).then(|| codex::Codex.name());
    of(kind).map(|p| p.name()).or_else(alone).unwrap_or(kind)
}

/// The name of a model as people say it.
pub fn model_name(id: &str) -> String {
    let known = all().find_map(|p| p.model_name(id));
    known.unwrap_or_else(|| id.to_string())
}

/// How people call who comes in through the door, by the name it gives itself.
pub fn visitor_name(client: &str) -> Option<&'static str> {
    let mut known = all().flat_map(|p| p.visits_as());
    known
        .find(|(_, own)| *own == client)
        .map(|(people, _)| *people)
}

/// Whose account an agent uses, by its kind.
pub fn account_of(kind: &str) -> Option<&'static dyn Program> {
    of(kind).or_else(|| is_alone(kind).then_some(&codex::Codex))
}

/// A program of these is running, and not something that it started.
pub fn is_itself(process: &str) -> bool {
    let name = process.to_ascii_lowercase();
    all().any(|p| name.strip_suffix(".exe") == Some(p.process()))
}

/// What the user chose for one session, and where Alibi listens to it.
#[derive(Default)]
pub struct Wish<'a> {
    pub folder: PathBuf,
    /// The session to continue. `None` starts a new one.
    pub resume: Option<String>,
    pub model: Option<String>,
    /// How long it thinks. Empty is what the program does by itself.
    pub effort: String,
    pub prompt: Option<String>,
    /// The name it has on the phone of the user, who can go on with it from there. It goes
    /// through the servers of its company, so `None` keeps the session on this computer.
    pub phone: Option<String>,
    /// With the Chrome of the user.
    pub chrome: bool,
    /// What the user wants every agent to know.
    pub instructions: String,
    /// `Receiver::url`.
    pub hooks: &'a str,
    /// `McpServer::url`.
    pub tools: Option<&'a str>,
    /// A folder of Alibi's own, for files of this session.
    pub private: PathBuf,
    /// As the user wrote them after `--` when they opened Alibi.
    pub extra: Vec<String>,
}

/// How to open it. Nothing in the user's own files is touched.
#[derive(Debug, Default)]
pub struct Plan {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// What has to be there before it opens.
    pub files: Vec<(PathBuf, String)>,
    /// When it is known before it begins.
    pub session_id: Option<String>,
}

impl Plan {
    /// Call before starting the program.
    pub fn write_files(&self) -> Result<(), String> {
        self.files
            .iter()
            .try_for_each(|(path, text)| write(path, text))
    }

    fn arg(&mut self, name: &str, value: impl Into<String>) {
        self.args.extend([name.to_string(), value.into()]);
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, text))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// How long it lasts before it starts again.
    pub minutes: u64,
    pub used: f32,
    pub resets: Option<Millis>,
}

/// A name for people, and what the program is told.
pub type Choices = &'static [(&'static str, &'static str)];

/// How long a model thinks, for those that call it like this.
const EFFORTS: Choices = &[
    ("Usual", ""),
    ("Low", "low"),
    ("Medium", "medium"),
    ("High", "high"),
    ("Highest", "xhigh"),
];

/// How a message of the user that was written in Alibi gets to a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// It asks for them: `Receiver::tell`.
    Asks,
    /// Typed in its box, which `Program::box_text` reads first.
    Typed,
    /// Nobody can tell what its terminal is doing, so the user presses Enter.
    ByHand,
}

/// What a program asks when it stops at a tool, from its own announcement of that tool.
pub(crate) fn wants(tool: &Value) -> String {
    let (name, input) = (text(tool, "tool_name"), &tool["tool_input"]);
    if name == "Task" {
        return format!("It asks to start an agent: {}", text(input, "description"));
    }
    match (text(input, "command"), text(input, "file_path")) {
        ("", "") => format!("It asks to use {name}"),
        ("", file) => format!("It asks to use {name} on {file}"),
        (command, _) => format!("It asks to run: {command}"),
    }
}

/// Files that a program only reads from its own folder. Alibi writes them when the user says so.
pub struct Piece {
    files: Vec<(PathBuf, String)>,
    /// For one that only takes them through its own command: that command, and the file it leaves.
    register: Option<(Vec<String>, PathBuf)>,
}

impl Piece {
    pub fn is_there(&self) -> bool {
        let same = |(path, text): &(PathBuf, String)| {
            std::fs::read_to_string(path).is_ok_and(|there| there == *text)
        };
        let known = self
            .register
            .as_ref()
            .is_none_or(|(_, left)| left.is_file());
        known && self.files.iter().all(same)
    }

    /// It may take seconds, so never on the thread of the window.
    pub fn add(&self) -> Result<(), String> {
        self.files
            .iter()
            .try_for_each(|(path, text)| write(path, text))?;
        let Some((command, left)) = &self.register else {
            return Ok(());
        };
        let (program, args) = command.split_first().ok_or("There is no command to run")?;
        let said = crate::process::quiet(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("Could not run {program}: {e}"))?;
        if said.status.success() && left.is_file() {
            return Ok(());
        }
        let all = [said.stderr, said.stdout].concat();
        let all = String::from_utf8_lossy(&all);
        let last = all.lines().rfind(|l| !l.trim().is_empty());
        Err(format!(
            "It did not take the files: {}",
            last.unwrap_or("it did not say why").trim()
        ))
    }

    /// Whether its own command has to take them too.
    pub fn registers(&self) -> bool {
        self.register.is_some()
    }

    /// Where they go, for who has to say yes.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|(path, _)| path.as_path())
    }
}

/// Turns what one of its hooks said into the common language: often the same, sometimes nothing,
/// sometimes more than one. One for each session, so it can remember. It also gets a `Null` every
/// couple of seconds, for a program that writes down more than its hooks tell.
pub type Hear = Box<dyn FnMut(Value) -> Vec<Value> + Send>;

pub trait Program: Sync {
    /// Kept with each agent in the history, so it never changes.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// Its executable, without `.exe`.
    fn process(&self) -> &'static str {
        self.id()
    }
    /// As people call the account it uses.
    fn account(&self) -> &'static str;
    /// For who chooses it, in a line.
    fn about(&self) -> &'static str;
    /// Where it is on this computer.
    fn found(&self) -> Option<PathBuf>;
    /// How to open it as the user wants.
    fn open(&self, wish: Wish) -> Result<Plan, String>;

    /// Those worth a button. The others are chosen inside the program.
    fn models(&self) -> Choices {
        &[]
    }
    fn efforts(&self) -> Choices {
        &[]
    }
    /// One of its models as people say it.
    fn model_name(&self, _id: &str) -> Option<String> {
        None
    }
    /// Its sessions can be followed from the phone, and how.
    fn phone(&self) -> Option<&'static str> {
        None
    }
    /// What to write in its terminal to follow an open session from the phone.
    fn phone_command(&self) -> Option<&'static str> {
        None
    }
    /// It can use the Chrome of the user, and what that needs.
    fn chrome(&self) -> Option<&'static str> {
        None
    }
    /// What it needs in its own folder to tell Alibi what it does.
    fn piece(&self) -> Option<Piece> {
        None
    }

    fn listen(&self) -> Hear {
        Box::new(|said| vec![said])
    }
    /// The answer to a hook that must not go on, by the name of the hook in the common language.
    fn refuse(&self, hook: &str, reason: &str) -> Value {
        match hook {
            "PreToolUse" => json!({ "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            } }),
            _ => json!({ "decision": "block", "reason": reason }),
        }
    }

    fn told(&self) -> Told {
        Told::ByHand
    }
    /// Whether nothing tells when the user answered a question in its terminal, and it is seen in
    /// that its box is back.
    fn answers_in_silence(&self) -> bool {
        false
    }
    /// What is written in the box for the next message. `None` when the box is not in sight.
    fn box_text(&self, _rows: &[String]) -> Option<String> {
        None
    }

    /// How much of the account is used, when the program can be asked. It takes a second or more,
    /// so never on the thread of the window.
    fn limits(&self) -> Option<Vec<Limit>> {
        None
    }
    /// Whether its sessions say it while they work.
    fn limits_later(&self) -> bool {
        false
    }
    /// Where it shows that itself, for one that does not tell Alibi.
    fn shows_limits(&self) -> Option<&'static str> {
        None
    }
    /// Its sessions that are open outside of Alibi. It runs the program.
    fn elsewhere(&self) -> Vec<Elsewhere> {
        Vec::new()
    }
    /// Its own command to use the tools of Alibi from outside, up to the name they get there.
    fn adds_tools(&self) -> Option<&'static [&'static str]> {
        None
    }
    /// How people call it when it comes in through the door, and the name it gives itself.
    fn visits_as(&self) -> Choices {
        &[]
    }
    /// What being connected does to the sessions that the user opens outside of Alibi.
    fn costs(&self) -> &'static str {
        "They do nothing in the sessions you open outside Alibi."
    }
    /// What to tell the user when the screen shows that it works and no hook of ours was heard.
    fn is_deaf(&self, _screen: &str) -> Option<&'static str> {
        None
    }
    /// Something in the environment that makes a session believe it is inside another.
    fn marks(&self, _variable: &str) -> bool {
        false
    }
}

/// The tools that only write down or read, so nobody has to be asked. Starting a worker or telling
/// it something does work, and the user is asked about it.
const HARMLESS: [&str; 8] = [
    "declare_claim",
    "attach_evidence",
    "show_work",
    "finish_report",
    "worker_status",
    "worker_result",
    "week_of_work",
    "suggest_block",
];

/// npm's `name.cmd` goes through `cmd.exe`, which mangles quotes and `&` in arguments, so the
/// executable behind it is preferred.
fn behind(found: PathBuf, inside: &str, exe: &str) -> PathBuf {
    fn look(folder: &Path, exe: &str, deep: u8) -> Option<PathBuf> {
        let there = folder.join(exe);
        if there.is_file() {
            return Some(there);
        }
        let all = std::fs::read_dir(folder).ok()?.flatten();
        let mut folders = all.map(|e| e.path()).filter(|p| deep > 0 && p.is_dir());
        folders.find_map(|folder| look(&folder, exe, deep - 1))
    }
    if found
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return found;
    }
    let packages = found
        .parent()
        .map(|dir| dir.join("node_modules").join(inside));
    packages.and_then(|p| look(&p, exe, 7)).unwrap_or(found)
}

fn text<'a>(said: &'a Value, key: &str) -> &'a str {
    said[key].as_str().unwrap_or_default()
}

/// Gives a tool and its arguments the names of the common language.
fn rename(said: &mut Value, tool: &str, names: &[(&str, &str)]) {
    said["tool_name"] = json!(tool);
    let Some(input) = said["tool_input"].as_object_mut() else {
        return;
    };
    for (own, common) in names {
        if let Some(value) = input.remove(*own) {
            input.insert(common.to_string(), value);
        }
    }
}

/// The session that Alibi opened, for a program whose hooks run in all of them. An agent can start
/// the same program again inside, and that one finds the address too.
#[derive(Default)]
struct Own {
    id: String,
    /// Only while it works can it start another. Else a new number is the user who began again.
    works: bool,
    /// Those that were the one before. The user can go back to them.
    before: Vec<String>,
}

impl Own {
    /// Whether another session says it. By then the hook has its common name.
    fn is_other(&mut self, said: &Value) -> bool {
        let id = text(said, "session_id");
        if !id.is_empty() && id != self.id {
            let asked = text(said, "hook_event_name") == "UserPromptSubmit";
            let back = asked && self.before.iter().any(|old| old == id);
            if self.works && !back {
                return true;
            }
            self.before.push(std::mem::replace(&mut self.id, id.into()));
        }
        match text(said, "hook_event_name") {
            "UserPromptSubmit" | "PreToolUse" => self.works = true,
            "Stop" | "StopFailure" | "StopCancelled" | "SessionEnd" => self.works = false,
            "Notification" if text(said, "notification_type") == "idle_prompt" => {
                self.works = false;
            }
            _ => {}
        }
        false
    }
}

/// What another session is about to do is checked too, and it is not written down here.
fn only_checked(mut said: Value) -> Option<Value> {
    said["alibi_aside"] = json!(true);
    (said["hook_event_name"] == "PreToolUse").then_some(said)
}

/// What a command printed and how it ended. Without a code nobody knows whether it worked, so
/// nothing is proven by it.
fn with_exit(said: &mut Value, code: Option<i64>, output: &str) {
    match code {
        Some(0) => said["tool_response"] = json!({ "stdout": output }),
        Some(code) => {
            said["hook_event_name"] = json!("PostToolUseFailure");
            said["error"] = json!(format!("Exit code {code}\n{output}"));
        }
        None => {
            said["tool_response"] =
                json!({ "stdout": output, "returnCodeInterpretation": "not told" });
        }
    }
}

/// JSON in plain letters, for what a shell carries: it may not know the others.
pub(crate) fn plain(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_has_its_own_id_and_no_piece_is_missing() {
        let mut ids: Vec<_> = all().map(|p| p.id()).chain([codex::ALONE]).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ALL.len() + 1);
        for p in all() {
            assert!(!p.name().is_empty() && !p.account().is_empty() && p.about().ends_with('.'));
            assert!(p.models().first().is_none_or(|(_, id)| id.is_empty()));
            assert!(p.efforts().first().is_none_or(|(_, id)| id.is_empty()));
            assert_eq!(p.phone().is_some(), p.phone_command().is_some());
            let read = p.box_text(&[]);
            assert!(
                read.is_none(),
                "{} sees a box where there is none",
                p.name()
            );
        }
        assert_eq!((name("codex"), name("newer")), ("Codex", "newer"));
        assert!(is_itself("Codex.exe") && is_itself("opencode.exe") && !is_itself("node.exe"));
    }

    /// Whoever adds a program should not have to look for its name all over Alibi.
    #[test]
    fn nobody_else_knows_a_program_by_name() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut files = Vec::new();
        let mut folders = vec![crates.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let skip = ["programs", "tests", "alibi-sim", "target", "examples"];
                    if !skip.iter().any(|s| path.ends_with(s)) {
                        folders.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        assert!(files.len() > 60, "it looks at the files of Alibi");
        let names = [
            "claude",
            "codex",
            "chatgpt",
            "opencode",
            "grok",
            "gemini",
            "openai",
            "anthropic",
        ];
        let mut found = Vec::new();
        for file in files {
            let all = std::fs::read_to_string(&file).unwrap();
            // Tests and the made up data of the demo tell of real programs.
            let all = all.split("#[cfg(test)]").next().unwrap();
            for (n, line) in all.lines().enumerate() {
                let line = line.trim();
                let lower = line.to_lowercase();
                let free = line.starts_with("//") || line.contains("// a name");
                if !free && names.iter().any(|name| lower.contains(name)) {
                    found.push(format!("{}:{}: {line}", file.display(), n + 1));
                }
            }
        }
        assert!(found.is_empty(), "\n{}", found.join("\n"));
    }
}
