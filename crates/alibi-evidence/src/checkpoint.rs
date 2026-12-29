//! How the files were before an agent began, kept in the project's own git and away from the
//! user's things: no branch, no commit of theirs and nothing they prepared is touched. Secrets,
//! big files and what git ignores are not kept, so going back leaves them as they are.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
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
    /// Its commit. `None` when it could not be made in time.
    pub id: Option<String>,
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

/// Why going back stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    pub why: String,
    /// How the files were until then, when some of them may have changed.
    pub before: Option<String>,
}

impl From<String> for Stopped {
    fn from(why: String) -> Self {
        Self { why, before: None }
    }
}

/// What a copy says about itself, besides its files. The names are from the top of the project.
#[derive(Default)]
struct Note {
    /// Too big, too private, or in use by a program that lets nobody read it.
    left: HashSet<String>,
    /// What git ignored. A folder ends in `/`.
    ignored: Vec<String>,
    /// Whether most files are in git byte by byte as on the disk, and those that are not as most.
    /// git may change the ends of lines, and going back has to give the same ones.
    raw: bool,
    odd: HashSet<String>,
}

impl Note {
    fn of(dir: &Path, id: &str) -> Result<Self, String> {
        let said = ask(dir, None, &["show", "-s", "--format=%b", id], "")?;
        let mut note = Self::default();
        for line in said.lines() {
            match line.split_once(' ') {
                Some(("left", path)) => _ = note.left.insert(path.into()),
                Some(("ignored", path)) => note.ignored.push(path.into()),
                Some(("odd", path)) => _ = note.odd.insert(path.into()),
                Some(("most", how)) => note.raw = how == "raw",
                _ => {}
            }
        }
        Ok(note)
    }

    fn write(&self) -> String {
        let mut text = "Files before an agent worked\n\n".to_string();
        text += if self.raw {
            "most raw\n"
        } else {
            "most converted\n"
        };
        let ignored = self.ignored.iter().map(|path| ("ignored", path));
        let left = self.left.iter().map(|path| ("left", path));
        let odd = self.odd.iter().map(|path| ("odd", path));
        for (what, path) in left.chain(ignored).chain(odd) {
            text += &format!("{what} {path}\n");
        }
        text
    }

    fn is_raw(&self, path: &str) -> bool {
        self.raw != self.odd.contains(path)
    }

    fn leaves(&self, path: &str) -> bool {
        self.left.contains(path) || self.left.iter().any(|l| is_under(path, l))
    }

    fn ignores(&self, path: &str) -> bool {
        self.ignored.iter().any(|i| path == i || is_under(path, i))
    }
}

/// Whether it is in this folder, which ends in `/`.
fn is_under(path: &str, folder: &str) -> bool {
    folder.ends_with('/') && path.starts_with(folder)
}

/// What git ignores. A folder counts as one only when git ignores the folder itself: in one that
/// just has nothing else, a new file is still a new file.
fn ignored(dir: &Path, index: &Index) -> Result<Vec<String>, String> {
    let list = |more: &[&str]| {
        let mut args = vec!["ls-files", "-z", "-o", "-i", "--exclude-standard"];
        args.extend(more);
        ask(dir, Some(index), &args, "")
    };
    let names = |all: String| -> Vec<String> {
        let all = all.split('\0').filter(|p| !p.is_empty());
        all.map(String::from).collect()
    };
    let (folders, mut found): (Vec<String>, _) = names(list(&["--directory", "--", "."])?)
        .into_iter()
        .partition(|path| path.ends_with('/'));
    let given = folders.join("\0");
    // It ends with 1 when there is none, and then all of them are looked into.
    let whole = match folders.is_empty() {
        true => String::new(),
        false => ask(dir, None, &["check-ignore", "-z", "--stdin"], &given).unwrap_or_default(),
    };
    let whole: HashSet<&str> = whole.split('\0').collect();
    for folder in folders {
        if whole.contains(folder.as_str()) {
            found.push(folder);
        } else {
            found.extend(names(list(&["--", &format!(":(literal){folder}")])?));
        }
    }
    Ok(found)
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

fn git_of_ours(dir: &Path, index: Option<&Index>) -> Command {
    let mut command = git(dir);
    // Nothing of this is a commit of the user, so their hooks have no say in it.
    command.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.safecrlf=false",
    ]);
    for who in ["AUTHOR", "COMMITTER"] {
        command.env(format!("GIT_{who}_NAME"), "Alibi");
        command.env(format!("GIT_{who}_EMAIL"), "alibi@localhost");
    }
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", &index.0);
    }
    command
}

fn ask(dir: &Path, index: Option<&Index>, args: &[&str], given: &str) -> Result<String, String> {
    let mut command = git_of_ours(dir, index);
    command.args(args);
    run(command, given)
}

/// Who it belongs to, as a part of a name in git.
fn plain(who: &str) -> String {
    let ok = |c: &char| c.is_ascii_alphanumeric() || *c == '-';
    who.chars().filter(ok).collect()
}

/// Where the folder is from the top of the project. Empty, or it ends in `/`.
fn prefix(dir: &Path) -> Result<String, String> {
    let said = ask(dir, None, &["rev-parse", "--show-prefix"], "")?;
    Ok(said.trim_end_matches(['\r', '\n']).into())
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
    let prefix = prefix(dir)?;
    let changed = || -> Result<Vec<String>, String> {
        let list = [
            "ls-files",
            "-z",
            "-m",
            "-o",
            "--exclude-standard",
            "--",
            ".",
        ];
        let all = ask(dir, Some(&index), &list, "")?;
        Ok(all
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(String::from)
            .collect())
    };
    let mut note = Note::default();
    let mut which = ".\0".to_string();
    for path in changed()? {
        let big = || dir.join(&path).metadata().is_ok_and(|m| m.len() > BIG);
        // A folder that git does not enter is another project.
        if path.ends_with('/') || is_private(Path::new(&path)) || big() {
            which += &format!(":(exclude,literal){}\0", path.trim_end_matches('/'));
            note.left.insert(format!("{prefix}{path}"));
        }
    }
    let add = [
        "add",
        "-A",
        "--ignore-errors",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
    ];
    if let Err(why) = ask(dir, Some(&index), &add, &which) {
        // One file that another program holds does not cost the copy of the others.
        let missed = changed()?.into_iter().map(|path| format!("{prefix}{path}"));
        let missed: Vec<String> = missed.filter(|path| !note.left.contains(path)).collect();
        if missed.is_empty() {
            return Err(why);
        }
        note.left.extend(missed);
    }
    let ignored = ignored(dir, &index)?.into_iter();
    note.ignored = ignored.map(|path| format!("{prefix}{path}")).collect();
    let sizes = [
        "ls-files",
        "-z",
        "--format=%(objectsize) %(path)",
        "--",
        ".",
    ];
    let sizes = ask(dir, Some(&index), &sizes, "").unwrap_or_default();
    let (mut raw, mut converted) = (HashSet::new(), HashSet::new());
    for (size, path) in sizes
        .split('\0')
        .filter_map(|one| one.trim_start().split_once(' '))
    {
        let here = dir.join(path).symlink_metadata().map(|m| m.len()).ok();
        let same = here.is_some() && here == size.parse().ok();
        let list = if same { &mut raw } else { &mut converted };
        list.insert(format!("{prefix}{path}"));
    }
    note.raw = raw.len() > converted.len();
    note.odd = if note.raw { converted } else { raw };
    let tree = ask(dir, Some(&index), &["write-tree"], "")?;
    let commit = ask(dir, None, &["commit-tree", tree.trim()], &note.write())?;
    Ok(commit.trim().into())
}

fn hold(dir: &Path, who: &str, at: i64, commit: &str) -> Result<(), String> {
    let place = format!("{PLACE}{who}/{at}");
    ask(dir, None, &["update-ref", &place, commit], "").map(|_| ())
}

/// Keeps how the files of `dir` are, for the session `who`, as they were at the moment `at`.
/// `None` if it is not wanted any more when they were read, because somebody writes in them
/// already. That there should be one is written down first, so nobody takes an older one for it.
pub fn keep(
    dir: &Path,
    who: &str,
    at: i64,
    wanted: &dyn Fn() -> bool,
) -> Result<Option<String>, String> {
    let who = plain(who);
    if who.is_empty() || who == BACK {
        return Err("nobody to keep it for".into());
    }
    let nothing = ask(
        dir,
        None,
        &["hash-object", "-w", "-t", "tree", "--stdin"],
        "",
    )?;
    hold(dir, &who, at, nothing.trim())?;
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
    let format = "--format=%(objecttype) %(objectname) %(refname)";
    let all = ask(dir, None, &["for-each-ref", format, &place], "").unwrap_or_default();
    let read = |line: &str| {
        let mut parts = line.splitn(3, ' ');
        let (kind, id, name) = (parts.next()?, parts.next()?, parts.next()?);
        let at = name.rsplit('/').next()?.parse().ok()?;
        let id = (kind == "commit").then(|| id.to_string());
        Some(Checkpoint { id, at })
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
    let (prefix, notes) = (prefix(dir)?, [Note::of(dir, from)?, Note::of(dir, to)?]);
    let mut parts = said.split('\0');
    let mut moved = Vec::new();
    while let (Some(how), Some(path)) = (parts.next(), parts.next()) {
        // Another repository inside this one is not ours to change.
        if how.contains("160000") || is_private(Path::new(path)) {
            continue;
        }
        let how = match how.chars().last() {
            Some('A') => How::New,
            Some('D') => How::Gone,
            _ => How::Changed,
        };
        // It was there and git ignored it, or it is there and git ignores it now.
        let whole = format!("{prefix}{path}");
        // One that is not on the disk any more is gone, whatever git ignores now.
        let here = how == How::New || dir.join(path).symlink_metadata().is_ok();
        let unseen =
            |n: &Note| n.leaves(&whole) || how != How::Changed && here && n.ignores(&whole);
        if !notes.iter().any(unseen) {
            let path = path.into();
            moved.push(Moved { path, how });
        }
    }
    Ok(moved)
}

/// The files that are different now.
pub fn since(dir: &Path, checkpoint: &str) -> Result<Vec<Moved>, String> {
    let now = write(dir)?;
    between(dir, checkpoint, &now)
}

/// Why this file cannot go back without touching something that nobody chose. `new` are the ones
/// that will be deleted before.
fn in_the_way(dir: &Path, moved: &Moved, new: &HashSet<PathBuf>) -> io::Result<Option<String>> {
    let path = dir.join(&moved.path);
    let look = |path: &Path| match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        // What is above it is a file.
        Err(e) if e.kind() == io::ErrorKind::NotADirectory => Ok(None),
        found => found.map(Some),
    };
    let above = path.ancestors().skip(1).take_while(|a| *a != dir);
    for place in above {
        // A link leads out of the folder, and a file would be lost.
        if let Some(found) = look(place)?
            && !found.is_dir()
            && !new.contains(place)
        {
            return Ok(Some(format!(
                "{} is not a folder any more",
                place.display()
            )));
        }
    }
    let Some(found) = look(&path)? else {
        return Ok(None);
    };
    // With links followed too: going back would take the whole folder with it.
    if found.is_dir() || path.is_dir() {
        return Ok(Some(format!("{} is a folder now", path.display())));
    }
    // `Foo.txt` is there because `foo.txt` is, which is kept.
    let same = |new: &PathBuf| {
        new.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
    };
    if moved.how == How::Gone && !new.iter().any(same) {
        return Ok(Some(format!("{} is there again", path.display())));
    }
    Ok(None)
}

/// Leaves those files as they were. How they are now is kept first, and that is what comes back:
/// to go back to it takes this back too.
pub fn go_back(dir: &Path, checkpoint: &str, files: &[String]) -> Result<String, Stopped> {
    let now = write(dir)?;
    hold(dir, BACK, millis(), &now)?;
    let (note, prefix) = (Note::of(dir, checkpoint)?, prefix(dir)?);
    let nothing = ask(dir, None, &["hash-object", "-t", "tree", "--stdin"], "")?;
    // Those that could not be read now cannot be brought back later.
    let unread = Note::of(dir, &now)?;
    let unread = |f: &&String| !is_private(Path::new(f)) && unread.leaves(&format!("{prefix}{f}"));
    if let Some(path) = files.iter().find(unread) {
        let why = format!("{path} is in use or too big to keep, so nothing was changed.");
        return Err(why.into());
    }
    // A name that only changed its capitals is one file, whichever of the two was chosen.
    let wanted: HashSet<String> = files.iter().map(|f| f.to_lowercase()).collect();
    let mut moved = between(dir, checkpoint, &now)?;
    let twice = |m: &Moved| {
        let same = |o: &&Moved| o.path.to_lowercase() == m.path.to_lowercase();
        moved.iter().filter(same).count() > 1
    };
    let twice: Vec<bool> = moved.iter().map(twice).collect();
    let mut twice = twice.into_iter();
    moved.retain(|m| {
        let twice = twice.next() == Some(true);
        files.contains(&m.path) || twice && wanted.contains(&m.path.to_lowercase())
    });
    let new = moved.iter().filter(|m| m.how == How::New);
    let new: HashSet<PathBuf> = new.map(|m| dir.join(&m.path)).collect();
    // All of it can be done, before any of it is.
    for m in &moved {
        let why = in_the_way(dir, m, &new).map_err(|e| format!("{}: {e}", m.path))?;
        if let Some(why) = why {
            return Err(format!("{why}, so nothing was changed.").into());
        }
    }
    let stopped = |why: String| Stopped {
        why,
        before: Some(now.clone()),
    };
    // First the new ones: `foo.txt` may be what `Foo.txt` was.
    for path in &new {
        fs::remove_file(path)
            .map_err(|e| stopped(format!("{} could not be deleted ({e}).", path.display())))?;
    }
    let source = format!("--source={checkpoint}");
    for raw in [true, false] {
        let old = moved.iter().filter(|m| m.how != How::New);
        let old = old.filter(|m| note.is_raw(&format!("{prefix}{}", m.path)) == raw);
        let old: String = old.map(|m| format!(":(literal){}\0", m.path)).collect();
        if old.is_empty() {
            continue;
        }
        let mut restore = git_of_ours(dir, None);
        if raw {
            restore.args(["-c", "core.autocrlf=false", "-c", "core.attributesFile="]);
            restore.env("GIT_ATTR_SOURCE", nothing.trim());
        }
        restore.args([
            "restore",
            "--worktree",
            &source,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ]);
        run(restore, &old).map_err(stopped)?;
    }
    Ok(now)
}
