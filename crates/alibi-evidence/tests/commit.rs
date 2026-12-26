//! A commit takes the files that were reviewed and leaves the rest of the project alone.

use std::path::Path;
use std::process::Command;

use alibi_evidence::{commit, to_commit};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn only_the_reviewed_files_are_committed() {
    let root = std::env::temp_dir().join(format!("alibi-commit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("app");
    std::fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "Test"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    for file in ["a.txt", "gone.txt", "mine.txt", "x.txt"] {
        write(file, "old\n");
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "first"]);

    write("a.txt", "new\n");
    write("[x].txt", "a name that is also a pattern\n");
    write("x.txt", "not reviewed\n");
    write("mine.txt", "prepared by the user\n");
    write("notes.txt", "never prepared\n");
    std::fs::remove_file(dir.join("gone.txt")).unwrap();
    git(&dir, &["add", "mine.txt"]);
    let files = ["a.txt", "[x].txt", "gone.txt", "same.txt"].map(String::from);
    let ready = to_commit(&dir, &files).unwrap();
    assert_eq!(ready.branch, "main");
    assert_eq!(ready.files, ["[x].txt", "a.txt", "gone.txt"]);

    // A hook of the project that says no leaves everything as it was.
    let hook = root.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho the check said no >&2\nexit 1\n").unwrap();
    let before = git(&root, &["status", "--porcelain"]);
    let why = commit(&dir, &ready.files, "Try").unwrap_err();
    assert!(why.contains("the check said no"), "{why}");
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
    std::fs::remove_file(&hook).unwrap();

    let message = "Fix \"it\"\n\nChecked:\n- npm test: 3 passed & 0 failed";
    let name = commit(&dir, &ready.files, message).unwrap();
    assert_eq!(name, git(&root, &["rev-parse", "--short", "HEAD"]));
    assert_eq!(git(&root, &["log", "-1", "--format=%B"]), message);
    let inside = git(&root, &["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(inside, "app/[x].txt\napp/a.txt\napp/gone.txt");
    let left = git(&root, &["status", "--porcelain"]);
    assert_eq!(left, "M  app/mine.txt\n M app/x.txt\n?? app/notes.txt");
    assert!(commit(&dir, &ready.files, "Again").is_err());
    std::fs::remove_dir_all(&root).unwrap();
}
