//! Going back touches the files that were asked and nothing else of the user.

use std::fs;
use std::path::Path;
use std::process::Command;

use alibi_evidence::checkpoint::{How, forget, go_back, keep, kept, since};

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn read(dir: &Path, name: &str) -> Option<String> {
    fs::read_to_string(dir.join(name)).ok()
}

/// Everything of git that the user would notice.
fn theirs(dir: &Path) -> String {
    let index = git(dir, &["ls-files", "--stage"]);
    let refs = git(
        dir,
        &["for-each-ref", "refs/heads", "refs/tags", "refs/stash"],
    );
    format!(
        "{index}{refs}{}",
        fs::read_to_string(dir.join(".git/HEAD")).unwrap()
    )
}

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    git(dir, &["init", "-q"]);
    git(dir, &["config", "core.autocrlf", "false"]);
    write(dir, ".gitignore", "local/\n");
    write(dir, "app/a.txt", "committed");
    write(dir, "app/gone.txt", "still here");
    write(dir, "other.txt", "other");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "one"]);
    temp
}

#[test]
fn only_what_was_asked_goes_back_and_that_too_can_be_undone() {
    let temp = project();
    let dir = temp.path();
    // The user has things half done: something prepared, something not, something new.
    write(dir, "app/a.txt", "prepared");
    git(dir, &["add", "app/a.txt"]);
    write(dir, "app/a.txt", "not prepared yet");
    write(dir, "notes [1].txt", "mine");
    write(dir, "local/x", "ignored");
    write(dir, ".env", "SECRET=1");
    let before = theirs(dir);
    let id = keep(dir, "session-1", &|| true).unwrap().unwrap();
    assert_eq!(theirs(dir), before);
    assert!(!git(dir, &["ls-tree", "-r", "--name-only", &id]).contains(".env"));

    write(dir, "app/a.txt", "by the agent");
    write(dir, "app/new.txt", "by the agent");
    write(dir, "notes [1].txt", "by the agent");
    fs::remove_file(dir.join("app/gone.txt")).unwrap();
    write(dir, "other.txt", "by the user meanwhile");
    write(dir, "local/x", "changed");
    write(dir, ".env", "SECRET=2");
    let mut moved = since(dir, &id).unwrap();
    moved.sort_by(|a, b| a.path.cmp(&b.path));
    let moved: Vec<_> = moved.iter().map(|m| (m.path.as_str(), m.how)).collect();
    assert_eq!(
        moved,
        [
            ("app/a.txt", How::Changed),
            ("app/gone.txt", How::Gone),
            ("app/new.txt", How::New),
            ("notes [1].txt", How::Changed),
            ("other.txt", How::Changed),
        ]
    );

    let files = [
        "app/a.txt",
        "app/gone.txt",
        "app/new.txt",
        "notes [1].txt",
        ".env",
    ];
    let files = files.map(String::from);
    let undo = go_back(dir, &id, &files).unwrap();
    assert_eq!(read(dir, "app/a.txt").unwrap(), "not prepared yet");
    assert_eq!(read(dir, "app/gone.txt").unwrap(), "still here");
    assert_eq!(read(dir, "app/new.txt"), None);
    assert_eq!(read(dir, "notes [1].txt").unwrap(), "mine");
    // What nobody asked for, and what Alibi never keeps.
    assert_eq!(read(dir, "other.txt").unwrap(), "by the user meanwhile");
    assert_eq!(read(dir, "local/x").unwrap(), "changed");
    assert_eq!(read(dir, ".env").unwrap(), "SECRET=2");
    assert_eq!(theirs(dir), before);

    go_back(dir, &undo, &files).unwrap();
    assert_eq!(read(dir, "app/a.txt").unwrap(), "by the agent");
    assert_eq!(read(dir, "app/new.txt").unwrap(), "by the agent");
    assert_eq!(read(dir, "app/gone.txt"), None);
    assert_eq!(theirs(dir), before);
}

#[test]
fn a_folder_inside_a_project_only_sees_itself() {
    let temp = project();
    let (dir, app) = (temp.path(), temp.path().join("app"));
    let id = keep(&app, "s", &|| true).unwrap().unwrap();
    write(dir, "other.txt", "outside");
    write(dir, "app/a.txt", "inside");
    let moved = since(&app, &id).unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].path, "a.txt");
    // A name that climbs out is not one of them.
    go_back(&app, &id, &["../other.txt".into(), "a.txt".into()]).unwrap();
    assert_eq!(read(dir, "app/a.txt").unwrap(), "committed");
    assert_eq!(read(dir, "other.txt").unwrap(), "outside");
}

#[test]
fn a_big_file_is_neither_kept_nor_deleted() {
    let temp = project();
    let dir = temp.path();
    let film = fs::File::create(dir.join("film.mp4")).unwrap();
    film.set_len(21 * 1024 * 1024).unwrap();
    let id = keep(dir, "s", &|| true).unwrap().unwrap();
    // Small enough now, so it would look like a new one.
    film.set_len(10).unwrap();
    assert_eq!(since(dir, &id).unwrap(), []);
    go_back(dir, &id, &["film.mp4".into()]).unwrap();
    assert!(dir.join("film.mp4").exists());
}

#[test]
fn they_are_listed_forgotten_and_never_half_made() {
    let temp = project();
    let dir = temp.path();
    assert_eq!(keep(dir, "s", &|| false).unwrap(), None);
    assert_eq!(kept(dir, "s"), []);
    let id = keep(dir, "s", &|| true).unwrap().unwrap();
    keep(dir, "another", &|| true).unwrap();
    let all = kept(dir, "s");
    assert_eq!((all.len(), &all[0].id), (1, &id));
    forget(dir, all[0].at);
    assert_eq!(kept(dir, "s").len(), 1);
    forget(dir, all[0].at + 60_000);
    assert_eq!(kept(dir, "s"), []);
    // Without git there is nothing to go back to, and it says so.
    let plain = tempfile::tempdir().unwrap();
    assert!(keep(plain.path(), "s", &|| true).is_err());
}

#[test]
fn before_the_first_commit_it_works_too() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    git(dir, &["init", "-q"]);
    write(dir, "a.txt", "one");
    let id = keep(dir, "s", &|| true).unwrap().unwrap();
    write(dir, "a.txt", "two");
    go_back(dir, &id, &["a.txt".into()]).unwrap();
    assert_eq!(read(dir, "a.txt").unwrap(), "one");
}
