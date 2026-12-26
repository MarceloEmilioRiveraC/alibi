//! Puts reviewed files in a commit: those files as they are now, and nothing else of the project.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::files::git;

#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    /// Empty when no branch is checked out.
    pub branch: String,
    /// The ones that are different from the last commit.
    pub files: Vec<String>,
}

fn run(mut command: Command, given: &str) -> Result<String, String> {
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
        // On its own, so a long list never waits for git while git waits for somebody to read.
        std::thread::spawn(move || _ = input.write_all(given.as_bytes()));
    }
    let output = child.wait_with_output().map_err(no)?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if output.status.success() {
        return Ok(text(&output.stdout));
    }
    let said = format!("{}\n{}", text(&output.stderr), text(&output.stdout));
    let said = said.trim();
    let from = said.len().saturating_sub(700);
    let from = (from..said.len()).find(|i| said.is_char_boundary(*i));
    Err(said[from.unwrap_or(0)..].to_string())
}

/// The files that differ from the last commit, as paths inside `dir`, and whether git knows them.
fn changed(dir: &Path) -> Result<Vec<(String, bool)>, String> {
    let mut command = git(dir);
    command.args(["rev-parse", "--show-prefix"]);
    let prefix = run(command, "").map_err(|e| match e.contains("not a git repository") {
        true => "This folder is not in a git repository.".to_string(),
        false => e,
    })?;
    let prefix = prefix.trim();
    let mut command = git(dir);
    command.args([
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ]);
    let all = run(command, "")?;
    let all = all.split('\0').filter_map(|entry| {
        let (state, path) = entry.split_at_checked(3)?;
        let path = path.strip_prefix(prefix)?;
        Some((path.to_string(), state != "?? "))
    });
    Ok(all.collect())
}

/// Which of the files can be committed, and where to.
pub fn to_commit(dir: &Path, files: &[String]) -> Result<Ready, String> {
    let wanted: HashSet<&str> = files.iter().map(String::as_str).collect();
    let changed = changed(dir)?.into_iter().map(|(path, _)| path);
    let mut files: Vec<String> = changed.filter(|p| wanted.contains(&**p)).collect();
    files.sort_unstable();
    let mut command = git(dir);
    command.args(["symbolic-ref", "--short", "-q", "HEAD"]);
    let branch = run(command, "").unwrap_or_default().trim().to_string();
    Ok(Ready { branch, files })
}

/// Commits those files. What else is changed or prepared in the project stays as it was. Returns
/// the short name of the commit.
pub fn commit(dir: &Path, files: &[String], message: &str) -> Result<String, String> {
    let wanted: HashSet<&str> = files.iter().map(String::as_str).collect();
    let with_files = |args: &[&str], files: &[&str]| {
        let mut command = git(dir);
        command
            .arg("--literal-pathspecs")
            .args(args)
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        run(command, &files.join("\0"))
    };
    let changed = changed(dir)?;
    let mine: Vec<_> = changed
        .iter()
        .filter(|(path, _)| wanted.contains(&**path))
        .collect();
    let all: Vec<&str> = mine.iter().map(|(path, _)| &**path).collect();
    let new: Vec<&str> = (mine.iter().filter(|(_, known)| !known))
        .map(|(path, _)| &**path)
        .collect();
    if all.is_empty() {
        return Err("These files are already in the last commit.".into());
    }
    if !new.is_empty() {
        with_files(&["add", "--intent-to-add"], &new)?;
    }
    let done = with_files(&["commit", "--quiet", "--only", "-m", message], &all);
    if let Err(why) = done {
        if !new.is_empty() {
            let _ = with_files(&["reset", "--quiet"], &new);
        }
        return Err(why);
    }
    let mut command = git(dir);
    command.args(["rev-parse", "--short", "HEAD"]);
    Ok(run(command, "").unwrap_or_default().trim().to_string())
}
