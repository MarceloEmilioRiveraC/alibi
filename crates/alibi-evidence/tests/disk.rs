use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use alibi_evidence::*;

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn touch(path: &Path) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
}

#[test]
fn fingerprint_follows_what_git_sees() {
    for with_git in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        if with_git {
            git(dir, &["init", "-q"]);
        }
        write(dir, ".gitignore", "target/\n");
        write(dir, "src/a.rs", "one");
        write(dir, "target/out.bin", "built");
        write(dir, ".env", "A=1");
        if with_git {
            git(dir, &["add", "src"]);
        }
        let mut prints = Fingerprinter::default();
        let mut now = || prints.fingerprint(dir).unwrap();
        let first = now();
        assert_eq!(first, fingerprint(dir).unwrap(), "git {with_git}: stable");

        touch(&dir.join("target/out.bin"));
        write(dir, "target/more.bin", "x");
        touch(&dir.join("src/a.rs"));
        assert_eq!(now(), first, "git {with_git}: only seen contents count");

        write(dir, "src/a.rs", "two");
        let edited = now();
        assert_ne!(edited, first, "git {with_git}: edit");
        write(dir, "src/new.rs", "");
        let added = now();
        assert_ne!(added, edited, "git {with_git}: untracked file");
        fs::remove_file(dir.join("src/a.rs")).unwrap();
        assert_ne!(now(), added, "git {with_git}: deleted file");

        // A secret counts by size and time, so it is never read.
        let before = now();
        touch(&dir.join(".env"));
        assert_ne!(now(), before, "git {with_git}: private file");
    }
}

#[test]
fn only_small_ordinary_files_may_be_copied() {
    for with_git in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("work");
        write(&dir, ".gitignore", "*.log\nbuild/\n");
        write(&dir, "src/a.rs", "ok");
        write(&dir, "src/run.log", "");
        write(&dir, "build/out.js", "");
        write(&dir, ".env", "A=1");
        write(&dir, "big.txt", &"x".repeat(1024 * 1024 + 1));
        write(temp.path(), "outside.txt", "");
        if with_git {
            git(&dir, &["init", "-q"]);
        }
        assert!(may_copy(&dir, Path::new("src/a.rs")), "git {with_git}");
        assert!(
            may_copy(&dir, &dir.join("src/a.rs")),
            "git {with_git}: absolute"
        );
        for no in [
            "src/run.log",
            "build/out.js",
            ".env",
            "big.txt",
            "../outside.txt",
            "gone",
            "src",
        ] {
            assert!(!may_copy(&dir, Path::new(no)), "git {with_git}: {no}");
        }
    }
}

const LONG: Duration = Duration::from_secs(60);

#[test]
fn rerun_reports_success_and_failure() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "here.txt", "from the folder\n");
    let ok = rerun(
        r#"cat here.txt && echo "two  words \"q\"" >&2"#,
        dir.path(),
        LONG,
    )
    .unwrap();
    assert_eq!(
        (ok.exit_code, ok.timed_out),
        (Some(0), false),
        "{}",
        ok.output
    );
    assert_eq!(
        ok.output.replace('\r', ""),
        "from the folder\ntwo  words \"q\"\n"
    );

    let bad = rerun("echo TOKEN=abc123; exit 3", dir.path(), LONG).unwrap();
    assert_eq!(bad.exit_code, Some(3));
    assert_eq!(bad.output.trim(), "TOKEN=[hidden]");

    let long = "echo START; head -c 3000000 /dev/zero | tr '\\0' x; echo; echo END";
    let much = rerun(long, dir.path(), LONG).unwrap();
    assert!(much.output.len() < 1024 * 1024 + 100);
    assert!(much.output.starts_with("START") && much.output.trim_end().ends_with("END"));
    assert!(much.output.contains("bytes cut"));
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
}

#[cfg(windows)]
#[test]
fn a_timeout_leaves_no_child_behind() {
    let dir = tempfile::tempdir().unwrap();
    // A native grandchild that records its Windows process id, and a background job that
    // would leave a file if it lived on.
    let command = "(sleep 12; echo late > late.txt) & \
        powershell -NoProfile -Command '$PID | Out-File -Encoding ascii pid.txt; Start-Sleep 60'";
    let started = Instant::now();
    let result = rerun(command, dir.path(), Duration::from_secs(8)).unwrap();
    assert!(result.timed_out && result.exit_code.is_none(), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "{:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(dir.path().join("pid.txt")).expect("the grandchild started");
    assert!(!alive(pid.trim().parse().unwrap()), "grandchild survived");
    std::thread::sleep(Duration::from_secs(6));
    assert!(
        !dir.path().join("late.txt").exists(),
        "background job survived"
    );
}

/// `cargo test -p alibi-evidence --test disk -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, not a check"]
fn time_on_5000_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    git(dir, &["init", "-q"]);
    let text = "fn f() {}\n".repeat(400);
    for i in 0..5000 {
        write(dir, &format!("src/m{}/f{i}.rs", i % 50), &text);
    }
    git(dir, &["-c", "core.autocrlf=false", "add", "."]);
    std::thread::sleep(Duration::from_millis(200));
    let mut prints = Fingerprinter::default();
    let mut hashes = Vec::new();
    for run in ["first", "second"] {
        let started = Instant::now();
        hashes.push(prints.fingerprint(dir).unwrap());
        println!("{run} run: {:?}", started.elapsed());
    }
    assert_eq!(hashes[0], hashes[1]);
}
