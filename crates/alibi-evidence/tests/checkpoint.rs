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

fn now() -> i64 {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap();
    since.as_millis() as i64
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
    let id = keep(dir, "session-1", now(), &|| true).unwrap().unwrap();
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
    let id = keep(&app, "s", now(), &|| true).unwrap().unwrap();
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
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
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
    assert_eq!(keep(dir, "s", now(), &|| false).unwrap(), None);
    // It says that there should be one, so an older one is not taken for it.
    let missing = kept(dir, "s");
    assert_eq!((missing.len(), &missing[0].id), (1, &None));
    forget(dir, i64::MAX);
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    keep(dir, "another", now(), &|| true).unwrap();
    let all = kept(dir, "s");
    assert_eq!((all.len(), &all[0].id), (1, &Some(id)));
    forget(dir, all[0].at);
    assert_eq!(kept(dir, "s").len(), 1);
    forget(dir, all[0].at + 60_000);
    assert_eq!(kept(dir, "s"), []);
    // Without git there is nothing to go back to, and it says so.
    let plain = tempfile::tempdir().unwrap();
    assert!(keep(plain.path(), "s", now(), &|| true).is_err());
}

#[test]
fn before_the_first_commit_it_works_too() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    git(dir, &["init", "-q"]);
    write(dir, "a.txt", "one");
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    write(dir, "a.txt", "two");
    go_back(dir, &id, &["a.txt".into()]).unwrap();
    assert_eq!(read(dir, "a.txt").unwrap(), "one");
}

/// What the agent did, what is asked to go back, and that nothing was changed.
fn refused(dir: &Path, id: &str, name: &str) {
    let moved = since(dir, id);
    let stopped = go_back(dir, id, &[name.into()]).expect_err(&format!("{name}: {moved:?}"));
    assert_eq!(stopped.before, None, "{stopped:?}");
}

#[test]
fn a_folder_that_took_the_place_of_a_file_is_not_lost() {
    let temp = project();
    let dir = temp.path();
    write(dir, ".gitignore", "*.log\n");
    write(dir, "data", "a file");
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    fs::remove_file(dir.join("data")).unwrap();
    write(dir, "data/.env", "SECRET=1");
    write(dir, "data/keep.log", "ignored");
    write(dir, "data/x.txt", "new");
    refused(dir, &id, "data");
    assert_eq!(read(dir, "data/.env").unwrap(), "SECRET=1");
    assert_eq!(read(dir, "data/keep.log").unwrap(), "ignored");
    // The other way round: a file where there was a folder.
    fs::remove_dir_all(dir.join("app")).unwrap();
    write(dir, "app", "now a file");
    refused(dir, &id, "app/a.txt");
    go_back(dir, &id, &["app/a.txt".into(), "app".into()]).unwrap();
    assert_eq!(read(dir, "app/a.txt").unwrap(), "committed");
}

#[test]
fn a_link_does_not_lead_out_of_the_folder() {
    let temp = project();
    let (dir, other) = (temp.path(), tempfile::tempdir().unwrap());
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    write(other.path(), "a.txt", "of somebody else");
    fs::remove_dir_all(dir.join("app")).unwrap();
    let link = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(dir.join("app"))
        .arg(other.path())
        .output()
        .unwrap();
    assert!(link.status.success(), "{link:?}");
    let _ = go_back(dir, &id, &["app/a.txt".into(), "app/gone.txt".into()]);
    assert_eq!(read(other.path(), "a.txt").unwrap(), "of somebody else");
    assert_eq!(read(other.path(), "gone.txt"), None);
}

#[test]
fn a_name_that_changed_its_capitals_comes_back() {
    let temp = project();
    let dir = temp.path();
    write(dir, "Foo.txt", "mine");
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    fs::rename(dir.join("Foo.txt"), dir.join("foo.txt")).unwrap();
    write(dir, "foo.txt", "by the agent");
    // Either name is the file.
    for name in ["Foo.txt", "foo.txt"] {
        let undo = go_back(dir, &id, &[name.into()]).unwrap();
        assert_eq!(read(dir, "Foo.txt").unwrap(), "mine");
        go_back(dir, &undo, &[name.into()]).unwrap();
        assert_eq!(read(dir, "foo.txt").unwrap(), "by the agent");
    }
}

#[test]
fn the_ends_of_lines_come_back_as_they_were() {
    let temp = project();
    let (dir, app) = (temp.path(), temp.path().join("app"));
    git(dir, &["config", "core.autocrlf", "true"]);
    write(dir, "app/run.sh", "one\ntwo\n");
    write(dir, "app/win.txt", "one\r\ntwo\r\n");
    write(dir, "app/more.txt", "three\r\n");
    for from in [dir, &app] {
        let id = keep(from, "s", now(), &|| true).unwrap().unwrap();
        for name in ["app/run.sh", "app/win.txt"] {
            write(dir, name, "agent\n");
        }
        let files = since(from, &id).unwrap().into_iter().map(|m| m.path);
        go_back(from, &id, &files.collect::<Vec<_>>()).unwrap();
        assert_eq!(read(dir, "app/run.sh").unwrap(), "one\ntwo\n");
        assert_eq!(read(dir, "app/win.txt").unwrap(), "one\r\ntwo\r\n");
    }
}

#[test]
fn what_git_ignored_is_not_a_new_file() {
    let temp = project();
    let dir = temp.path();
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    write(dir, ".gitignore", "local/\napp/a.txt\nother.txt\n");
    write(dir, "local/x", "mine");
    let before = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    write(dir, ".gitignore", "");
    let moved = since(dir, &before).unwrap();
    let names: Vec<_> = moved.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(names, [".gitignore"]);
    go_back(dir, &before, &["local/x".into()]).unwrap();
    assert_eq!(read(dir, "local/x").unwrap(), "mine");
    // From a folder inside, what was too big is known by the same name.
    let film = fs::File::create(dir.join("app/film.mp4")).unwrap();
    film.set_len(21 * 1024 * 1024).unwrap();
    let id2 = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    film.set_len(10).unwrap();
    assert_eq!(since(&dir.join("app"), &id2).unwrap(), []);
    assert!(since(dir, &id).is_ok());
}

#[test]
fn an_ignored_file_does_not_hide_its_folder() {
    let temp = project();
    let dir = temp.path();
    write(dir, ".gitignore", "*.log\nlocal/\n");
    write(dir, "local/deep/x", "ignored");
    write(dir, "api/keep.log", "ignored");
    write(dir, "src/keep.log", "ignored");
    write(dir, "src/a.txt", "mine");
    git(dir, &["init", "-q", "inner"]);
    write(dir, "inner/f.txt", "of another project");
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    write(dir, "api/main.ts", "by the agent");
    fs::remove_file(dir.join("src/a.txt")).unwrap();
    fs::remove_dir_all(dir.join("inner/.git")).unwrap();
    let moved = since(dir, &id).unwrap();
    let moved: Vec<_> = moved.iter().map(|m| (m.path.as_str(), m.how)).collect();
    assert_eq!(moved, [("api/main.ts", How::New), ("src/a.txt", How::Gone)]);
    let files = ["api/main.ts".to_string(), "src/a.txt".to_string()];
    let undo = go_back(dir, &id, &files).unwrap();
    assert_eq!(read(dir, "api/main.ts"), None);
    assert_eq!(read(dir, "src/a.txt").unwrap(), "mine");
    go_back(dir, &undo, &files).unwrap();
    assert_eq!(read(dir, "api/main.ts").unwrap(), "by the agent");
    assert_eq!(read(dir, "src/a.txt"), None);
}

#[test]
#[cfg(windows)]
fn a_file_in_use_costs_neither_the_copy_nor_the_way_back() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let temp = project();
    let dir = temp.path();
    write(dir, "db.sqlite", "in use");
    git(dir, &["init", "-q", "nested"]);
    write(dir, "nested/a.txt", "of another project");
    let lock = |name: &str, share: u32| {
        let mut how = fs::OpenOptions::new();
        how.read(true)
            .share_mode(share)
            .open(dir.join(name))
            .unwrap()
    };
    let held = lock("db.sqlite", 0);
    let id = keep(dir, "s", now(), &|| true).unwrap().unwrap();
    drop(held);
    assert_eq!(since(dir, &id).unwrap(), []);

    write(dir, "app/a.txt", "by the agent");
    write(dir, "other.txt", "by the agent");
    // What cannot be kept now is not said to have gone back.
    let held = lock("other.txt", 0);
    refused(dir, &id, "other.txt");
    drop(held);
    // Others can read it, but nobody can change it.
    let held = lock("other.txt", 1);
    let files = ["app/a.txt".to_string(), "other.txt".to_string()];
    let before = go_back(dir, &id, &files).unwrap_err().before.unwrap();
    drop(held);
    go_back(dir, &before, &files).unwrap();
    assert_eq!(read(dir, "app/a.txt").unwrap(), "by the agent");
    assert_eq!(read(dir, "other.txt").unwrap(), "by the agent");
}
