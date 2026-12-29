//! How the files were before an agent began, kept in the project's own git and away from the
//! user's things: no branch, no commit of theirs and nothing they prepared is touched. Secrets,
//! big files and what git ignores are not kept, so going back leaves them as they are.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::commit::run;
use crate::files::{git, is_private};

/// Where they are in git. Only `git push --mirror` would send them.
const PLACE: &str = "refs/alibi/";
/// How the files were right before going back.
const BACK: &str = "back";
const BIG: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// Its commit.
    pub id: String,
    /// In milliseconds.
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// It was not there, so going back deletes it.
    New,
    Changed,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    /// From the folder that was asked, with `/`.
    pub path: String,
    pub how: How,
}

/// A list of its own for git, so the one of the user stays as it is.
struct Index(PathBuf);

impl Drop for Index {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn millis() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as i64)
}

fn ask(dir: &Path, index: Option<&Index>, args: &[&str], given: &str) -> Result<String, String> {
    let mut command = git(dir);
    // Nothing of this is a commit of the user, so their hooks have no say in it.
    command.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.safecrlf=false",
    ]);
    command.args(args);
    for who in ["AUTHOR", "COMMITTER"] {
        command.env(format!("GIT_{who}_NAME"), "Alibi");
        command.env(format!("GIT_{who}_EMAIL"), "alibi@localhost");
    }
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", &index.0);
    }
    run(command, given)
}

/// Who it belongs to, as a part of a name in git.
fn plain(who: &str) -> String {
    let ok = |c: &char| c.is_ascii_alphanumeric() || *c == '-';
    who.chars().filter(ok).collect()
}

/// Writes down how the files are now, in a commit that nobody points to.
fn write(dir: &Path) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let own = ask(
        dir,
        None,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        "",
    )?;
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let index = format!("alibi-index-{}-{number}", std::process::id());
    let index = Index(std::env::temp_dir().join(index));
    // It knows most files already, so only what changed is read again.
    let own = PathBuf::from(own.trim_end_matches(['\r', '\n']));
    if own.exists() {
        fs::copy(&own, &index.0).map_err(|e| format!("could not read the index of git: {e}"))?;
    }
    let changed = [
        "ls-files",
        "-z",
        "-m",
        "-o",
        "--exclude-standard",
        "--",
        ".",
    ];
    let mut left: Vec<String> = Vec::new();
    for path in ask(dir, Some(&index), &changed, "")?.split('\0') {
        let big = || dir.join(path).metadata().is_ok_and(|m| m.len() > BIG);
        if !path.is_empty() && (is_private(Path::new(path)) || big()) {
            left.push(path.into());
        }
    }
    let mut which = ".\0".to_string();
    for path in &left {
        which += &format!(":(exclude,literal){path}\0");
    }
    let add = [
        "add",
        "-A",
        "--ignore-errors",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
    ];
    ask(dir, Some(&index), &add, &which)?;
    let tree = ask(dir, Some(&index), &["write-tree"], "")?;
    let note = format!("Files before an agent worked\n\n{}", left.join("\0"));
    // git keeps no zeros in a message.
    let note = note.replace('\0', "\n");
    let commit = ask(dir, None, &["commit-tree", tree.trim()], &note)?;
    Ok(commit.trim().into())
}

fn hold(dir: &Path, who: &str, at: i64, commit: &str) -> Result<(), String> {
    let place = format!("{PLACE}{who}/{at}");
    ask(dir, None, &["update-ref", &place, commit], "").map(|_| ())
}

/// Keeps how the files of `dir` are, for the session `who`. `None` if it is not wanted any more
/// when they were read, because somebody writes in them already.
pub fn keep(dir: &Path, who: &str, wanted: &dyn Fn() -> bool) -> Result<Option<String>, String> {
    let (who, at) = (plain(who), millis());
    if who.is_empty() || who == BACK {
        return Err("nobody to keep it for".into());
    }
    let commit = write(dir)?;
    if !wanted() {
        return Ok(None);
    }
    hold(dir, &who, at, &commit)?;
    Ok(Some(commit))
}

/// The ones of a session, the oldest first.
pub fn kept(dir: &Path, who: &str) -> Vec<Checkpoint> {
    let place = format!("{PLACE}{}/", plain(who));
    let format = "--format=%(objectname) %(refname)";
    let all = ask(dir, None, &["for-each-ref", format, &place], "").unwrap_or_default();
    let read = |line: &str| {
        let (id, name) = line.split_once(' ')?;
        let at = name.rsplit('/').next()?.parse().ok()?;
        Some(Checkpoint { id: id.into(), at })
    };
    let mut all: Vec<Checkpoint> = all.lines().filter_map(read).collect();
    all.sort_by_key(|c| c.at);
    all
}

/// Lets go of the ones from before that moment, of every session.
pub fn forget(dir: &Path, before: i64) {
    let format = "--format=%(refname)";
    let all = ask(dir, None, &["for-each-ref", format, PLACE], "").unwrap_or_default();
    let old = |name: &&str| {
        let at = name
            .rsplit('/')
            .next()
            .and_then(|at| at.parse::<i64>().ok());
        at.is_some_and(|at| at < before)
    };
    let old: String = all
        .lines()
        .filter(old)
        .map(|name| format!("delete {name}\n"))
        .collect();
    if !old.is_empty() {
        let _ = ask(dir, None, &["update-ref", "--stdin"], &old);
    }
}

/// What was too big or too private to keep.
fn left_out(dir: &Path, id: &str) -> Result<HashSet<String>, String> {
    let note = ask(dir, None, &["show", "-s", "--format=%b", id], "")?;
    Ok(note.lines().map(String::from).collect())
}

fn between(dir: &Path, from: &str, to: &str) -> Result<Vec<Moved>, String> {
    let args = [
        "diff",
        "--raw",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--ignore-submodules=all",
        "--relative",
        from,
        to,
        "--",
        ".",
    ];
    let said = ask(dir, None, &args, "")?;
    let mut left = left_out(dir, from)?;
    left.extend(left_out(dir, to)?);
    let mut parts = said.split('\0');
    let mut moved = Vec::new();
    while let (Some(how), Some(path)) = (parts.next(), parts.next()) {
        // Another repository inside this one is not ours to change.
        if how.contains("160000") || left.contains(path) || is_private(Path::new(path)) {
            continue;
        }
        moved.push(Moved {
            path: path.into(),
            how: match how.chars().last() {
                Some('A') => How::New,
                Some('D') => How::Gone,
                _ => How::Changed,
            },
        });
    }
    Ok(moved)
}

/// The files that are different now.
pub fn since(dir: &Path, checkpoint: &str) -> Result<Vec<Moved>, String> {
    let now = write(dir)?;
    between(dir, checkpoint, &now)
}

/// Whether deleting this name deletes a file of the folder, and not one that a link leads to.
fn is_inside(dir: &Path, path: &Path) -> bool {
    let place = path.parent().and_then(|p| p.canonicalize().ok());
    let (Some(place), Ok(root)) = (place, dir.canonicalize()) else {
        return false;
    };
    let kind = path.symlink_metadata().map(|m| m.file_type());
    place.starts_with(root) && kind.is_ok_and(|k| !k.is_dir())
}

/// Leaves those files as they were. How they are now is kept first, and that is what comes back:
/// to go back to it takes this back too.
pub fn go_back(dir: &Path, checkpoint: &str, files: &[String]) -> Result<String, String> {
    let now = write(dir)?;
    hold(dir, BACK, millis(), &now)?;
    let wanted: HashSet<&str> = files.iter().map(String::as_str).collect();
    let mut moved = between(dir, checkpoint, &now)?;
    moved.retain(|m| wanted.contains(m.path.as_str()));
    let new = moved.iter().filter(|m| m.how == How::New);
    let new: Vec<PathBuf> = new.map(|m| dir.join(&m.path)).collect();
    // All of it can be done, before any of it is.
    if let Some(path) = new.iter().find(|path| !is_inside(dir, path)) {
        return Err(format!(
            "{} is not a file of this folder, so nothing was changed.",
            path.display()
        ));
    }
    let old: String = moved
        .iter()
        .filter(|m| m.how != How::New)
        .map(|m| format!(":(literal){}\0", m.path))
        .collect();
    if !old.is_empty() {
        let source = format!("--source={checkpoint}");
        let restore = [
            "restore",
            "--worktree",
            &source,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        ask(dir, None, &restore, &old)?;
    }
    for path in new {
        fs::remove_file(&path).map_err(|e| {
            format!(
                "{} could not be deleted ({e}). The others are as they were.",
                path.display()
            )
        })?;
    }
    Ok(now)
}
