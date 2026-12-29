//! Where an agent works: the folder of the project, or a copy of its own.

use std::path::{Path, PathBuf};

use crate::process::quiet;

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
