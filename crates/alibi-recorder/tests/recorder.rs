use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use alibi_core::*;
use alibi_recorder::{Answer, Ran, Recorder, Show, ShowStep};

struct Bench {
    recorder: Recorder,
    world: World,
    root: String,
    done: bool,
    diff: Option<alibi_recorder::Diff>,
}

impl Bench {
    fn new(home: &Path, project: &Path) -> Self {
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "x",
            ],
        ] {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(project)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let root = project.display().to_string();
        let mut bench = Self {
            recorder: Recorder::start(home.into(), 0),
            world: World::default(),
            root: root.clone(),
            done: false,
            diff: None,
        };
        bench.tell(vec![
            Change::Agent(Agent {
                id: 1,
                project_id: 1,
                parent_id: None,
                name: "a".into(),
                kind: "claude".into(),
                model: String::new(),
                is_local: false,
                cwd: root,
                state: AgentState::Working,
                external_id: None,
                started_at: 1,
                ended_at: None,
            }),
            Change::Task(Task {
                id: 2,
                agent_id: 1,
                title: "t".into(),
                created_at: 5,
                finished_at: None,
                reviewed_at: None,
                outcome: None,
            }),
        ]);
        bench
    }

    fn tell(&mut self, changes: Vec<Change>) {
        changes.iter().cloned().for_each(|c| self.world.apply(c));
        self.recorder.record(changes);
    }

    fn edit(&mut self, event: Id, file: &str, text: &str) {
        let path = Path::new(&self.root).join(file);
        let before = std::fs::read_to_string(&path).ok();
        std::fs::write(&path, text).unwrap();
        self.tell(vec![Change::Event(Event {
            id: event,
            agent_id: 1,
            at: event,
            duration_ms: 1,
            kind: EventKind::Edit,
            tool: "Edit".into(),
            path: None,
            summary: "".into(),
        })]);
        self.recorder
            .edited(1, event, &self.root, &path.display().to_string(), before);
    }

    fn run(&self, command: &str, exit: i32) {
        self.run_while(command, exit, || {});
    }

    /// `meanwhile` happens between the start of the command and its end.
    fn run_while(&self, command: &str, exit: i32, meanwhile: impl FnOnce()) {
        let root = self.root.clone();
        self.recorder.watch().before("call", &root, command);
        meanwhile();
        self.recorder.ran(Ran {
            task_id: 2,
            cwd: root.clone(),
            root,
            command: command.into(),
            output: "test result: ok. 3 passed; 0 failed".into(),
            exit_code: Some(exit),
            call: "call".into(),
        });
    }

    fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !ready(self) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "never happened: {what}"
            );
            match self
                .recorder
                .answers()
                .recv_timeout(Duration::from_millis(50))
            {
                Ok(Answer::Loaded(c) | Answer::Changes(c)) => {
                    c.into_iter().for_each(|c| self.world.apply(c))
                }
                Ok(Answer::RerunDone(_)) => self.done = true,
                Ok(Answer::Diff(_, d)) => self.diff = Some(d),
                Ok(Answer::Problem(p)) => panic!("{p}"),
                _ => {}
            }
        }
    }

    fn verdict(&self) -> Verdict {
        self.world.verdict(&self.world.tasks[&2])
    }
}

#[test]
fn a_check_proves_only_the_files_it_ran_on() {
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(project.path().join("a.txt"), "one\ntwo\n").unwrap();
    let mut b = Bench::new(home.path(), project.path());
    // The user's own change, not committed: it is not the agent's work.
    std::fs::write(project.path().join("a.txt"), "ONE\ntwo\n").unwrap();

    b.edit(10, "a.txt", "ONE\n2\n");
    b.run("cargo test", 0);
    b.until("proven", |b| b.verdict() == Verdict::Proven);

    b.edit(11, "a.txt", "ONE\n2\nthree\n");
    b.until("out of date after an edit", |b| {
        b.verdict() == Verdict::Outdated
    });

    // A change by anyone while it ran.
    let file = project.path().join("a.txt");
    b.run_while("cargo test", 0, || std::fs::write(&file, "x\n").unwrap());
    let count = |b: &Bench| {
        b.world
            .claims(2)
            .iter()
            .map(|c| b.world.evidence(c.id).len())
            .sum::<usize>()
    };
    b.until("second run recorded", |b| count(b) == 2);
    assert_eq!(b.verdict(), Verdict::Outdated);

    // A pipe hides the result, so it is no proof either.
    b.run("cargo test | tail -3", 0);
    b.until("third run recorded", |b| count(b) == 3);
    assert_ne!(b.verdict(), Verdict::Proven);

    b.run("cargo test", 101);
    b.until("failed", |b| b.verdict() == Verdict::Failed);

    // One of the two failed, so the older pass of neither holds.
    b.run("cargo test", 0);
    b.until("passes again", |b| b.verdict() == Verdict::Proven);
    b.run("cargo fmt --check && cargo test", 101);
    b.until("one of two failed", |b| b.verdict() == Verdict::Failed);

    // A folder that is not this one proves nothing about this one.
    let before = count(&b);
    b.run("cd .. && cargo test", 0);
    b.until("run elsewhere recorded", |b| count(b) == before + 1);
    assert_ne!(b.verdict(), Verdict::Proven);

    let task = b.world.tasks[&2].clone();
    b.recorder.diff(1, &task, &b.root);
    b.until("diff", |b| b.diff.is_some());
    let diff = b.diff.take().unwrap();
    assert_eq!(
        (diff.files, diff.added, diff.removed),
        (1, 2, 1),
        "{}",
        diff.text
    );
    assert!(
        diff.text.starts_with("diff --git a/a.txt b/a.txt"),
        "{}",
        diff.text
    );
}

#[test]
fn a_rerun_is_alibis_own_and_only_for_known_checks() {
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(
        project.path().join("package.json"),
        r#"{"scripts":{"test":"node -e \"process.exit(0)\""}}"#,
    )
    .unwrap();
    let mut b = Bench::new(home.path(), project.path());
    b.tell(vec![Change::Claim(Claim {
        id: 3,
        task_id: 2,
        text: "Tests pass".into(),
        source: ClaimSource::Agent,
    })]);

    let root = b.root.clone();
    b.recorder.rerun(
        2,
        &root,
        vec![(3, "npm test".into()), (3, "echo hello > made.txt".into())],
    );
    b.until("rerun finished", |b| b.done);
    let levels: Vec<_> = b
        .world
        .evidence(3)
        .iter()
        .map(|e| (e.level, e.passed))
        .collect();
    assert_eq!(levels, [(Level::Rerun, true)]);
    assert!(!project.path().join("made.txt").exists());
    assert_eq!(b.verdict(), Verdict::Proven);
}

/// One page that shows a cart, on a port of its own.
fn page() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let home = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                let _ = stream.read(&mut [0; 2048]);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<h1>Cart</h1>",
                );
            });
        }
    });
    home
}

#[test]
fn a_page_that_was_filmed_is_proof_until_the_files_change() {
    let (home, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(project.path().join("a.html"), "one").unwrap();
    let mut b = Bench::new(home.path(), project.path());
    let (told, hears) = std::sync::mpsc::channel();
    b.recorder.show(Show {
        task_id: 2,
        root: b.root.clone(),
        claim: "The cart opens".into(),
        proves: true,
        steps: vec![ShowStep::Open("/".into()), ShowStep::See("Cart".into())],
        home: Some(page()),
        on_shown: Box::new(move |went| told.send(went).unwrap()),
    });
    match hears.recv_timeout(Duration::from_secs(40)).unwrap() {
        Err(why) if why.starts_with("No Edge") => return,
        went => assert!(went.unwrap().contains("ok: See Cart")),
    }
    b.until("filmed", |b| b.verdict() == Verdict::Proven);
    let claim = b.world.claims(2)[0].id;
    let shown = b.world.evidence(claim)[0].clone();
    assert_eq!(shown.kind, EvidenceKind::Recording);
    b.edit(10, "a.html", "two");
    b.until("out of date", |b| b.verdict() == Verdict::Outdated);
}
