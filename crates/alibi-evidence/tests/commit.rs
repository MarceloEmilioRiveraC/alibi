//! A commit takes the files that were reviewed and leaves the rest of the project alone.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use alibi_evidence::{commit, to_commit};

fn git(dir: &Path, args: &[&str]) -> String {
    let (ok, out) = try_git(dir, args);
    assert!(ok, "{args:?}: {out}");
    out
}

fn try_git(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    let out = out.unwrap();
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    (out.status.success(), text)
}

struct Repo {
    _home: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn new(files: &[&str]) -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("a project");
        std::fs::create_dir_all(root.join("app")).unwrap();
        let repo = Self { _home: home, root };
        git(&repo.root, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(&repo.root, &["config", key, value]);
        }
        for file in files {
            repo.write(file, "old\n");
        }
        git(&repo.root, &["add", "."]);
        git(&repo.root, &["commit", "-qm", "first"]);
        repo
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn hook(&self, text: &str) {
        self.write(".git/hooks/pre-commit", &format!("#!/bin/sh\n{text}\n"));
    }

    fn state(&self) -> String {
        git(&self.root, &["status", "--porcelain"])
    }

    fn ready(&self, files: &[&str]) -> Result<alibi_evidence::Ready, String> {
        to_commit(&self.root, &names(files), &[])
    }

    fn commit(&self, files: &[&str]) -> Result<String, String> {
        commit(&self.root, &names(files), "Try")
    }
}

fn names(files: &[&str]) -> Vec<String> {
    files.iter().map(|f| f.to_string()).collect()
}

#[test]
fn only_the_reviewed_files_are_committed() {
    let repo = Repo::new(&["app/a.txt", "app/gone.txt", "app/mine.txt", "app/x.txt"]);
    repo.write("app/a.txt", "new\n");
    repo.write("app/[x].txt", "a name that is also a pattern\n");
    repo.write("app/x.txt", "not reviewed\n");
    repo.write("app/mine.txt", "prepared by the user\n");
    repo.write("app/notes.txt", "never prepared\n");
    std::fs::remove_file(repo.root.join("app/gone.txt")).unwrap();
    let dir = repo.root.join("app");
    git(&dir, &["add", "mine.txt"]);
    let edited = [dir.join("x.txt").display().to_string()];
    let files = names(&["A.txt", "[x].txt", "gone.txt", "same.txt"]);
    let ready = to_commit(&dir, &files, &edited).unwrap();
    assert_eq!(ready.branch, "main");
    assert_eq!(ready.files, ["[x].txt", "a.txt", "gone.txt"]);
    assert_eq!(ready.left, ["same.txt", "x.txt"]);

    // A hook of the project that says no leaves everything as it was.
    repo.hook("echo the check said no >&2\nexit 1");
    let before = repo.state();
    let why = commit(&dir, &ready.files, "Try").unwrap_err();
    assert!(why.contains("the check said no"), "{why}");
    repo.hook("exit 1");
    assert_ne!(commit(&dir, &ready.files, "Try").unwrap_err(), "");
    assert_eq!(repo.state(), before);
    repo.hook("exit 0");

    let long = "x".repeat(40_000);
    let message = format!("Fix \"it\"\n\nChecked:\n- npm test: 3 passed & 0 failed\n{long}");
    let name = commit(&dir, &ready.files, &message).unwrap();
    assert_eq!(name, git(&dir, &["rev-parse", "--short", "HEAD"]));
    assert_eq!(git(&dir, &["log", "-1", "--format=%B"]), message);
    let inside = git(&dir, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(inside, "app/[x].txt\napp/a.txt\napp/gone.txt");
    assert_eq!(
        repo.state(),
        "M  app/mine.txt\n M app/x.txt\n?? app/notes.txt"
    );
    assert!(commit(&dir, &ready.files, "Again").is_err());
}

#[test]
fn what_the_user_has_half_done_is_left_alone() {
    let repo = Repo::new(&["a.txt", "b.txt"]);
    let root = &repo.root;
    git(root, &["checkout", "-q", "-b", "other"]);
    repo.write("a.txt", "other\n");
    git(root, &["commit", "-qam", "other"]);
    git(root, &["checkout", "-q", "main"]);
    repo.write("a.txt", "main\n");
    git(root, &["commit", "-qam", "main"]);
    let refused = |what: &str| {
        repo.write("b.txt", "from the agent\n");
        let before = (repo.state(), git(root, &["rev-parse", "HEAD"]));
        for why in [
            repo.ready(&["b.txt"]).unwrap_err(),
            repo.commit(&["b.txt"]).unwrap_err(),
        ] {
            assert!(why.contains(what), "{what}: {why}");
        }
        assert_eq!((repo.state(), git(root, &["rev-parse", "HEAD"])), before);
        git(root, &["checkout", "-q", "HEAD", "--", "b.txt"]);
    };
    for (start, what) in [
        (&["merge", "other"][..], "a merge"),
        (&["cherry-pick", "other"], "a cherry-pick"),
        (&["rebase", "other"], "a rebase"),
        (&["revert", "HEAD~1"], "a revert"),
    ] {
        assert!(!try_git(root, start).0, "{start:?} should stop");
        refused(what);
        git(root, &[start[0], "--abort"]);
    }
    // Conflicts without any of those: something kept aside that does not fit any more.
    repo.write("a.txt", "aside\n");
    git(root, &["stash", "-q"]);
    repo.write("a.txt", "again\n");
    git(root, &["commit", "-qam", "again"]);
    assert!(!try_git(root, &["stash", "pop"]).0);
    refused("conflicts");
    git(root, &["reset", "-q", "--hard"]);
    git(root, &["checkout", "-q", "--detach"]);
    refused("No branch");
}

#[test]
fn a_file_the_user_took_out_of_git_stays_out() {
    let repo = Repo::new(&["a.txt", "local.txt", "old.txt"]);
    repo.write("old.txt", "it has its own words\n");
    git(&repo.root, &["commit", "-qam", "second"]);
    git(&repo.root, &["rm", "-q", "--cached", "local.txt"]);
    git(&repo.root, &["mv", "old.txt", "new.txt"]);
    repo.write("a.txt", "new\n");
    let ready = repo.ready(&["a.txt", "local.txt", "new.txt"]).unwrap();
    assert_eq!(ready.files, ["a.txt", "new.txt", "old.txt"]);
    assert_eq!(ready.left, ["local.txt"]);
    let before = repo.state();
    repo.hook("exit 1");
    repo.commit(&["a.txt", "local.txt"]).unwrap_err();
    assert_eq!(repo.state(), before);
}

#[test]
fn the_hooks_of_the_project_work_as_always() {
    let repo = Repo::new(&["a.js"]);
    repo.write("a.js", "SECRET\n");
    repo.hook("if git diff --cached -- '*.js' | grep -q SECRET; then echo a secret; exit 1; fi");
    assert!(repo.commit(&["a.js"]).unwrap_err().contains("a secret"));
    // One that leaves a program behind does not keep anybody waiting.
    repo.hook("sleep 20 &");
    let start = Instant::now();
    repo.commit(&["a.js"]).unwrap();
    assert!(start.elapsed() < Duration::from_secs(12));
}
