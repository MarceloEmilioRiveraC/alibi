//! Puts reviewed files in a commit: those files as they are now, and nothing else of the project.
//! What the user has half done in git (a merge, a rebase, files prepared for later) is not touched.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::files::git;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ready {
    pub branch: String,
    /// The ones that are different from the last commit.
    pub files: Vec<String>,
    /// The ones that changed and cannot go in it from here.
    pub left: Vec<String>,
}

/// All that a pipe gives, on its own thread so git never waits for somebody to read.
fn drain(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (send, all) = mpsc::channel();
    std::thread::spawn(move || {
        let mut part = [0; 16 * 1024];
        while let Ok(n) = pipe.read(&mut part)
            && n > 0
            && send.send(part[..n].to_vec()).is_ok()
        {}
    });
    all
}

pub(crate) fn run(mut command: Command, given: &str) -> Result<String, String> {
    let no = |e: std::io::Error| format!("git could not be started: {e}");
    let mut child = command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(no)?;
    if let Some(mut input) = child.stdin.take() {
        let given = given.to_string();
        std::thread::spawn(move || _ = input.write_all(given.as_bytes()));
    }
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let status = child.wait().map_err(no)?;
    // A hook may leave a program behind that keeps the pipes open for ever, so once git is gone
    // only what it already said is waited for.
    let text = |pipe: Option<mpsc::Receiver<Vec<u8>>>| {
        let mut all = Vec::new();
        while let Some(Ok(part)) =
            (pipe.as_ref()).map(|p| p.recv_timeout(Duration::from_millis(700)))
        {
            all.extend(part);
        }
        String::from_utf8_lossy(&all).into_owned()
    };
    let (out, err) = (text(out), text(err));
    if status.success() {
        return Ok(out);
    }
    // Windows and Unix line endings are not why.
    let endings = |l: &&str| !l.starts_with("warning: in the working copy of");
    let said: Vec<&str> = err.lines().chain(out.lines()).filter(endings).collect();
    let said = said.join("\n");
    let said = said.trim();
    if said.is_empty() {
        return Err(match status.code() {
            Some(code) => format!("git said no without a reason (code {code})."),
            None => "git was stopped.".into(),
        });
    }
    let from = said.len().saturating_sub(1500);
    let from = (from..said.len()).find(|i| said.is_char_boundary(*i));
    Err(said[from.unwrap_or(0)..].to_string())
}

fn ask(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = git(dir);
    command.args(args);
    run(command, "")
}

/// The branch, if this is a moment to commit in it.
fn branch(dir: &Path) -> Result<String, String> {
    let inside = ask(dir, &["rev-parse", "--absolute-git-dir"]);
    let inside = inside.map_err(|e| match e.contains("not a git repository") {
        true => "This folder is not in a git repository.".to_string(),
        false => e,
    })?;
    let inside = PathBuf::from(inside.trim_end_matches(['\r', '\n']));
    let halfway = [
        ("MERGE_HEAD", "a merge"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
        ("REVERT_HEAD", "a revert"),
        ("rebase-merge", "a rebase"),
        ("rebase-apply", "a rebase"),
        ("sequencer", "a series of commits"),
    ];
    if let Some((_, what)) = halfway.iter().find(|(f, _)| inside.join(f).exists()) {
        return Err(format!(
            "You are in the middle of {what} here. Finish it or cancel it first."
        ));
    }
    if !ask(dir, &["ls-files", "--unmerged"])?.is_empty() {
        return Err("Some files here have conflicts that nobody has resolved yet.".into());
    }
    let name = ask(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).unwrap_or_default();
    match name.trim() {
        "" => Err("No branch is checked out here, so a commit would be easy to lose. Choose a branch first.".into()),
        name => Ok(name.into()),
    }
}

/// How this computer compares names.
fn plain(path: &str) -> String {
    match cfg!(windows) {
        true => path.replace('\\', "/").to_lowercase(),
        false => path.to_string(),
    }
}

struct Changed {
    /// By its plain name: as git calls it, and whether git knows it already.
    files: HashMap<String, (String, bool)>,
    /// Taken out of git by the user and still on the disk. What they want with them is not ours to
    /// guess.
    let_go: HashSet<String>,
}

/// The files inside `dir` that differ from the last commit.
fn changed(dir: &Path) -> Result<Changed, String> {
    let prefix = ask(dir, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.trim_end_matches(['\r', '\n']);
    let args = [
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ];
    let (mut files, mut let_go) = (HashMap::new(), HashSet::new());
    for entry in ask(dir, &args)?.split('\0') {
        let Some((state, path)) = entry.split_at_checked(3) else {
            continue;
        };
        let Some(path) = path.strip_prefix(prefix) else {
            continue;
        };
        let known = state != "?? ";
        // Once as gone from git and once as new.
        if let Some((path, _)) = files.insert(plain(path), (path.to_string(), known)) {
            let_go.insert(path);
        }
    }
    files.retain(|_, (path, _)| !let_go.contains(path));
    Ok(Changed { files, let_go })
}

/// Which of the files can be committed, and where to. `edited` are all that the agent wrote in, as
/// it called them, to say which ones are not here.
pub fn to_commit(dir: &Path, files: &[String], edited: &[String]) -> Result<Ready, String> {
    let branch = branch(dir)?;
    let changed = changed(dir)?;
    let mut ready = Ready {
        branch,
        ..Ready::default()
    };
    let known = ask(dir, &["ls-files", "-z"])?;
    let known: HashSet<String> = known.split('\0').map(plain).collect();
    let home = format!(
        "{}/",
        plain(&dir.display().to_string()).trim_end_matches('/')
    );
    let mut seen = HashSet::new();
    for file in files {
        let name = plain(file);
        match changed.files.get(&name) {
            Some((path, _)) => ready.files.push(path.clone()),
            // As in the last commit, so there is nothing to say of it.
            None if known.contains(&name) && !changed.let_go.contains(file) => {}
            None => ready.left.push(file.clone()),
        }
        seen.insert(name);
    }
    for file in edited {
        let name = plain(file);
        let name = name.strip_prefix(&home).unwrap_or(&name);
        if let Some((path, _)) = changed.files.get(name)
            && seen.insert(name.to_string())
        {
            ready.left.push(path.clone());
        }
    }
    // A file that was moved with git goes with its old name, or both would stay.
    let args = [
        "diff",
        "--cached",
        "--name-status",
        "--relative",
        "-z",
        "-M",
        "--diff-filter=R",
    ];
    let moved = ask(dir, &args).unwrap_or_default();
    let moved: Vec<&str> = moved.split('\0').collect();
    for [_, old, new] in moved.as_chunks().0 {
        if ready.files.iter().any(|f| f == new) && changed.files.contains_key(&plain(old)) {
            ready.files.push(old.to_string());
        }
    }
    ready.files.sort_unstable();
    ready.files.dedup();
    Ok(ready)
}

/// A message of any length, for as long as git needs it.
struct Words(PathBuf);

impl Words {
    fn new(message: &str) -> Result<Self, String> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("alibi-message-{}-{count}.txt", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, message).map_err(|e| format!("The message was not kept: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for Words {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Commits those files. What else is changed or prepared in the project stays as it was. Returns
/// the short name of the commit.
pub fn commit(dir: &Path, files: &[String], message: &str) -> Result<String, String> {
    // It may be another moment than when they were listed.
    branch(dir)?;
    let changed = changed(dir)?;
    let mine: Vec<_> = (files.iter())
        .filter_map(|f| changed.files.get(&plain(f)))
        .collect();
    if mine.is_empty() {
        return Err("These files are already in the last commit.".into());
    }
    let with_files = |args: &[&str], only_new: bool| {
        // Told one by one: the option of git for all of them would reach the hooks too, and there
        // a check of "*.js" would find nothing.
        let files = mine.iter().filter(|(_, known)| !only_new || !known);
        let files: Vec<_> = files.map(|(path, _)| format!(":(literal){path}")).collect();
        let mut command = git(dir);
        command
            .args(args)
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        run(command, &files.join("\0"))
    };
    let some_new = mine.iter().any(|(_, known)| !known);
    let words = Words::new(message)?;
    let from = words.0.display().to_string();
    let undo = |why| {
        if some_new {
            let _ = with_files(&["reset", "--quiet"], true);
        }
        Err(why)
    };
    if some_new && let Err(why) = with_files(&["add", "--intent-to-add"], true) {
        return undo(why);
    }
    if let Err(why) = with_files(&["commit", "--quiet", "--only", "-F", &from], false) {
        return undo(why);
    }
    let name = ask(dir, &["rev-parse", "--short", "HEAD"]);
    Ok(name.unwrap_or_default().trim().to_string())
}
