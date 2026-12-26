//! Turns what the agents do into evidence and keeps it. Everything slow happens on its own
//! thread, so the window never waits for a disk, git or a test run.

mod diff;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use alibi_core::*;
use alibi_evidence::{
    Act, Check, Fingerprinter, all_tests_passed, checks_of, may_copy, place, redact, rerun,
    some_test_passed, summarise, walk,
};
pub use alibi_evidence::{Act as ShowStep, Film, Walked, can_rerun, home, usual_claim};
use alibi_store::Store;
pub use diff::file_in;

/// A fingerprint no folder has: the files changed while the check ran.
const MOVED: &str = "changed while it ran";
/// The fingerprint of a folder that is gone or cannot be read.
const UNKNOWN: &str = "unknown";
/// Room the history may take on the disk.
const MOST_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Shorter than the time the hook is given.
const LONGEST_WAIT: Duration = Duration::from_secs(5);
/// Browsers open at once, however many agents want to show something.
const BROWSERS: usize = 3;
const SWEEP: Duration = Duration::from_secs(3600);
const LONGEST_RERUN: Duration = Duration::from_secs(15 * 60);

/// A command an agent ran, as its own program reported it.
#[derive(Clone, Debug)]
pub struct Ran {
    pub task_id: Id,
    /// The folder of the session. Evidence is tied to its fingerprint.
    pub root: String,
    /// Where the command ran, often the same folder.
    pub cwd: String,
    pub command: String,
    pub output: String,
    pub exit_code: Option<i32>,
    /// The call it was, as given to `Watch::before`.
    pub call: String,
}

/// Told how the recording went, step by step, or why there is none.
pub type OnShown = Box<dyn FnOnce(Result<String, String>) + Send>;

/// Pages to use and film as proof of a claim.
pub struct Show {
    pub task_id: Id,
    pub root: String,
    /// What it proves, as a person would say it.
    pub claim: String,
    /// `false` when it is only something to look at.
    pub proves: bool,
    pub steps: Vec<Act>,
    /// Completes addresses that start with `/`.
    pub home: Option<String>,
    pub on_shown: OnShown,
}

enum Job {
    Show(Show),
    Shown {
        show: Show,
        before: String,
        film: Result<Film, String>,
    },
    Record(Vec<Change>),
    Ran(Ran),
    Edited {
        agent_id: Id,
        event_id: Id,
        root: String,
        path: String,
        before: Option<String>,
    },
    Look(String),
    Rerun {
        task_id: Id,
        root: String,
        checks: Vec<(Id, String)>,
    },
    Reran {
        claim_id: Id,
        root: String,
        subject: String,
        before: String,
        result: Outcome,
    },
    /// Only checks that mean the same on their own are ever run by Alibi.
    NotRerun,
    RerunDone(Id),
    Blob(String),
    Diff {
        agent_id: Id,
        task_id: Id,
        root: String,
        from: Millis,
        to: Millis,
    },
    Wipe,
}

type Outcome = Result<alibi_evidence::RerunResult, String>;

#[derive(Debug)]
pub enum Answer {
    /// The saved history, once, at the start.
    Loaded(Vec<Change>),
    /// Already saved: only show them.
    Changes(Vec<Change>),
    Blob(String, Vec<u8>),
    Diff(Id, Diff),
    RerunDone(Id),
    Wiped,
    Problem(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    /// Unified diff of every file, as git writes it.
    pub text: String,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

pub struct Recorder {
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
    watch: Watch,
    asked: Cell<Instant>,
}

/// Fingerprints taken just before a check starts, by its call. The hook waits for them, so the
/// check cannot start first.
#[derive(Clone, Default)]
pub struct Watch(Arc<Mutex<Watched>>);

#[derive(Default)]
struct Watched {
    prints: HashMap<String, Fingerprinter>,
    taken: HashMap<String, (String, String)>,
}

impl Watch {
    /// Call it before the command runs. Without it a check that passes proves nothing.
    pub fn before(&self, call: &str, root: &str, command: &str) {
        if call.is_empty() || checks_of(command).is_empty() {
            return;
        }
        let start = Instant::now();
        let mut watched = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let print = watched.prints.entry(root.into()).or_default();
        let hash = print.fingerprint(Path::new(root));
        // Later than this the agent's program stopped waiting.
        if let Ok(hash) = hash
            && start.elapsed() < LONGEST_WAIT
        {
            if watched.taken.len() > 500 {
                watched.taken.clear();
            }
            watched.taken.insert(call.into(), (root.into(), hash));
        }
    }

    fn take(&self, call: &str) -> Option<(String, String)> {
        let mut watched = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        watched.taken.remove(call)
    }
}

impl Recorder {
    /// `oldest`: finished work that ended before is forgotten first.
    pub fn start(dir: PathBuf, oldest: Millis) -> Self {
        let (jobs, inbox) = mpsc::channel();
        let (outbox, answers) = mpsc::channel();
        let watch = Watch::default();
        let (again, seen) = (jobs.clone(), watch.clone());
        let films = studio(&dir.join("browser"), &jobs);
        std::thread::spawn(move || match Store::open(&dir) {
            Ok(store) => {
                // Only one Alibi has this folder open, so no browser is using these.
                let _ = std::fs::remove_dir_all(dir.join("browser"));
                let _ = store.prune(oldest, MOST_BYTES);
                Desk::new(store, again, films, outbox, seen).work(&inbox);
            }
            Err(e) => {
                let _ = outbox.send(Answer::Problem(format!("Nothing will be saved: {e}")));
            }
        });
        Self {
            jobs,
            answers,
            watch,
            asked: Instant::now().into(),
        }
    }

    pub fn watch(&self) -> Watch {
        self.watch.clone()
    }

    /// When it got its last job, so its answers can be expected.
    pub fn last_asked(&self) -> Instant {
        self.asked.get()
    }

    pub fn answers(&self) -> &Receiver<Answer> {
        &self.answers
    }

    pub fn record(&self, changes: Vec<Change>) {
        if !changes.is_empty() {
            self.send(Job::Record(changes));
        }
    }

    pub fn ran(&self, ran: Ran) {
        self.send(Job::Ran(ran));
    }

    /// `before`: the file as it was, if the agent's program told.
    pub fn edited(
        &self,
        agent_id: Id,
        event_id: Id,
        root: &str,
        path: &str,
        before: Option<String>,
    ) {
        self.send(Job::Edited {
            agent_id,
            event_id,
            root: root.into(),
            path: path.into(),
            before,
        });
    }

    /// Takes the fingerprint again, for changes made outside the agents.
    pub fn look(&self, root: &str) {
        // It happens by itself every few seconds, so nobody hurries for its answer.
        let _ = self.jobs.send(Job::Look(root.into()));
    }

    /// Uses the pages in a hidden browser and keeps the recording as evidence.
    pub fn show(&self, show: Show) {
        self.send(Job::Show(show));
    }

    /// Runs these checks again, by claim. Commands that are not known checks are left out.
    pub fn rerun(&self, task_id: Id, root: &str, checks: Vec<(Id, String)>) {
        self.send(Job::Rerun {
            task_id,
            root: root.into(),
            checks,
        });
    }

    pub fn blob(&self, key: &str) {
        self.send(Job::Blob(key.into()));
    }

    pub fn diff(&self, agent_id: Id, task: &Task, root: &str) {
        self.send(Job::Diff {
            agent_id,
            task_id: task.id,
            root: root.into(),
            from: task.created_at,
            to: task.finished_at.unwrap_or_else(now),
        });
    }

    /// Forgets everything.
    pub fn wipe(&self) {
        self.send(Job::Wipe);
    }

    fn send(&self, job: Job) {
        self.asked.set(Instant::now());
        let _ = self.jobs.send(job);
    }
}

type Shoot = (Show, String);

/// The threads that open browsers.
fn studio(private: &Path, jobs: &Sender<Job>) -> Sender<Shoot> {
    let (films, orders) = mpsc::channel::<Shoot>();
    let orders = Arc::new(Mutex::new(orders));
    for _ in 0..BROWSERS {
        let (orders, jobs, private) = (orders.clone(), jobs.clone(), private.to_path_buf());
        std::thread::spawn(move || {
            loop {
                let order = orders.lock().unwrap_or_else(PoisonError::into_inner).recv();
                let Ok((show, before)) = order else { return };
                let film = walk(&show.steps, show.home.as_deref(), &private);
                if jobs.send(Job::Shown { show, before, film }).is_err() {
                    return;
                }
            }
        });
    }
    films
}

struct Desk {
    store: Store,
    jobs: Sender<Job>,
    films: Sender<Shoot>,
    out: Sender<Answer>,
    watch: Watch,
    prints: HashMap<String, Fingerprinter>,
    trees: HashMap<String, String>,
    /// Folders to look at once there is nothing more urgent.
    dirty: HashSet<String>,
    claims: HashMap<(Id, String), Id>,
    /// The last copy of each file an agent changed.
    latest: HashMap<(Id, String), String>,
    /// When old recordings were last forgotten.
    swept: Instant,
}

impl Desk {
    fn new(
        store: Store,
        jobs: Sender<Job>,
        films: Sender<Shoot>,
        out: Sender<Answer>,
        watch: Watch,
    ) -> Self {
        Self {
            store,
            jobs,
            films,
            out,
            watch,
            prints: HashMap::new(),
            trees: HashMap::new(),
            dirty: HashSet::new(),
            claims: HashMap::new(),
            latest: HashMap::new(),
            swept: Instant::now(),
        }
    }

    fn work(mut self, inbox: &Receiver<Job>) {
        match self.store.load() {
            Ok(changes) => {
                self.learn(&changes);
                self.answer(Answer::Loaded(changes));
            }
            Err(e) => self.answer(Answer::Problem(format!(
                "The history could not be read: {e}"
            ))),
        }
        loop {
            let job = match inbox.try_recv() {
                Ok(job) => job,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {
                    if let Some(root) = self.dirty.iter().next().cloned() {
                        self.fingerprint(&root);
                        continue;
                    }
                    match inbox.recv() {
                        Ok(job) => job,
                        Err(_) => return,
                    }
                }
            };
            self.handle(job);
        }
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Show(show) => {
                let before = self.fingerprint(&show.root);
                let _ = self.films.send((show, before));
            }
            Job::Shown { show, before, film } => self.shown(show, &before, film),
            Job::Record(changes) => {
                self.learn(&changes);
                self.save(&changes);
                let accepted = |c: &Change| matches!(c, Change::Task(t) if t.reviewed_at.is_some());
                if changes.iter().any(accepted) || self.swept.elapsed() > SWEEP {
                    self.swept = Instant::now();
                    let _ = self.store.forget_recordings();
                }
            }
            Job::Ran(ran) => self.ran(&ran),
            Job::Edited {
                agent_id,
                event_id,
                root,
                path,
                before,
            } => {
                self.edited(agent_id, event_id, &root, &path, before);
            }
            Job::Look(root) => {
                self.dirty.insert(root);
            }
            Job::Rerun {
                task_id,
                root,
                checks,
            } => self.rerun(task_id, root, checks),
            Job::Reran {
                claim_id,
                root,
                subject,
                before,
                result,
            } => {
                self.reran(claim_id, &root, subject, &before, result);
            }
            Job::NotRerun => self.answer(Answer::Problem(
                "These checks need what the agent had set up. Send the work back to run them."
                    .into(),
            )),
            Job::RerunDone(task) => self.answer(Answer::RerunDone(task)),
            Job::Blob(key) => match self.store.blob(&key) {
                Ok(bytes) => self.answer(Answer::Blob(key, bytes)),
                Err(e) => self.answer(Answer::Problem(format!("A saved output is missing: {e}"))),
            },
            Job::Diff {
                agent_id,
                task_id,
                root,
                from,
                to,
            } => {
                let diff = self.diff(agent_id, &root, from, to);
                self.answer(Answer::Diff(task_id, diff));
            }
            Job::Wipe => match self.store.wipe() {
                Ok(()) => {
                    self.claims.clear();
                    self.latest.clear();
                    self.trees.clear();
                    self.answer(Answer::Wiped);
                }
                Err(e) => self.answer(Answer::Problem(format!("Could not forget everything: {e}"))),
            },
        }
    }

    fn answer(&self, answer: Answer) {
        let _ = self.out.send(answer);
    }

    fn learn(&mut self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::Claim(c) => {
                    self.claims.insert((c.task_id, c.text.clone()), c.id);
                }
                Change::Tree { cwd, hash } => {
                    self.trees.insert(cwd.clone(), hash.clone());
                }
                _ => {}
            }
        }
    }

    fn save(&self, changes: &[Change]) {
        if let Err(e) = self.store.record_all(changes) {
            self.answer(Answer::Problem(format!("Could not save: {e}")));
        }
    }

    fn publish(&mut self, changes: Vec<Change>) {
        self.learn(&changes);
        self.save(&changes);
        self.answer(Answer::Changes(changes));
    }

    /// The fingerprint of the folder now. Tells the window when it is a new one.
    fn fingerprint(&mut self, root: &str) -> String {
        self.dirty.remove(root);
        let print = self.prints.entry(root.into()).or_default();
        match print.fingerprint(Path::new(root)) {
            Ok(hash) => {
                if self.trees.get(root) != Some(&hash) {
                    self.publish(vec![Change::Tree {
                        cwd: root.into(),
                        hash: hash.clone(),
                    }]);
                }
                hash
            }
            Err(e) => {
                // Nothing is known about the files now, so older proof must not look current.
                if self.trees.get(root).is_none_or(|known| known != UNKNOWN) {
                    self.publish(vec![Change::Tree {
                        cwd: root.into(),
                        hash: UNKNOWN.into(),
                    }]);
                    if Path::new(root).exists() {
                        self.answer(Answer::Problem(format!("Could not read {root}: {e}")));
                    }
                }
                MOVED.into()
            }
        }
    }

    fn ran(&mut self, ran: &Ran) {
        let checks = checks_of(&ran.command);
        let before = self.watch.take(&ran.call);
        if checks.is_empty() {
            // Any command may write files.
            self.dirty.insert(ran.root.clone());
            return;
        }
        let hash = self.fingerprint(&ran.root);
        let steady = before.is_some_and(|(root, then)| root == ran.root && then == hash);
        let hash = if steady { hash } else { MOVED.into() };
        let output = redact(&ran.output);
        let blob = self.keep(output.as_bytes());
        let several = checks.len() > 1;
        let mut changes = Vec::new();
        for check in checks {
            let place = place(Path::new(&ran.root), Path::new(&ran.cwd), &check);
            let inside = place.is_some();
            let (summary, passed) = judge(ran, &check, &output, several, steady && inside, inside);
            let claim_id = self.claim(ran.task_id, &check.claim, &mut changes);
            changes.push(Change::Evidence(Evidence {
                id: new_id(),
                claim_id,
                kind: match passed {
                    Some(_) => EvidenceKind::Command,
                    None => EvidenceKind::Note,
                },
                level: Level::Observed,
                passed: passed == Some(true),
                tree_hash: hash.clone(),
                summary,
                subject: redact(&placed(&check, place.as_deref(), &ran.cwd)),
                blob: blob.clone(),
                created_at: now(),
            }));
        }
        self.publish(changes);
    }

    fn claim(&mut self, task_id: Id, text: &str, changes: &mut Vec<Change>) -> Id {
        *self
            .claims
            .entry((task_id, text.into()))
            .or_insert_with(|| {
                let id = new_id();
                changes.push(Change::Claim(Claim {
                    id,
                    task_id,
                    text: text.into(),
                    source: ClaimSource::Alibi,
                }));
                id
            })
    }

    fn keep(&self, bytes: &[u8]) -> Option<String> {
        self.store
            .put_blob(bytes)
            .map_err(|e| self.answer(Answer::Problem(format!("Could not save an output: {e}"))))
            .ok()
    }

    fn edited(&mut self, agent_id: Id, event_id: Id, root: &str, path: &str, told: Option<String>) {
        self.dirty.insert(root.into());
        let (dir, file) = (Path::new(root), Path::new(path));
        if !may_copy(dir, file) {
            return;
        }
        let Ok(content) = std::fs::read(dir.join(file)) else {
            return;
        };
        let Some(blob) = self.keep(&content) else {
            return;
        };
        let before = match (told, self.latest.get(&(agent_id, path.into()))) {
            (Some(text), _) => self.keep(text.as_bytes()),
            (None, Some(blob)) => Some(blob.clone()),
            (None, None) => committed(dir, file).and_then(|bytes| self.keep(&bytes)),
        };
        let saved = self
            .store
            .add_snapshot(event_id, path, before.as_deref(), &blob);
        self.note(saved);
        self.latest.insert((agent_id, path.into()), blob);
    }

    fn note(&self, result: alibi_store::Result<()>) {
        if let Err(e) = result {
            self.answer(Answer::Problem(format!("Could not save a file copy: {e}")));
        }
    }

    fn rerun(&mut self, task_id: Id, root: String, checks: Vec<(Id, String)>) {
        let before = self.fingerprint(&root);
        let jobs = self.jobs.clone();
        std::thread::spawn(move || {
            let own = Path::new(&root);
            let safe = |subject: &str| {
                let checks = checks_of(subject);
                can_rerun(subject) && checks.iter().all(|c| place(own, own, c).is_some())
            };
            let (checks, refused): (Vec<_>, Vec<_>) =
                checks.into_iter().partition(|(_, subject)| safe(subject));
            if checks.is_empty() && !refused.is_empty() {
                let _ = jobs.send(Job::NotRerun);
            }
            for (claim_id, subject) in checks {
                let result =
                    rerun(&subject, Path::new(&root), LONGEST_RERUN).map_err(|e| e.to_string());
                let (root, before) = (root.clone(), before.clone());
                if jobs
                    .send(Job::Reran {
                        claim_id,
                        root,
                        subject,
                        before,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = jobs.send(Job::RerunDone(task_id));
        });
    }

    fn reran(&mut self, claim_id: Id, root: &str, subject: String, before: &str, result: Outcome) {
        let after = self.fingerprint(root);
        let tree_hash = if after == before { after } else { MOVED.into() };
        let (passed, summary, output) = match result {
            Ok(r) if r.timed_out => (false, "Stopped after 15 minutes".into(), r.output),
            Ok(r) => {
                let output = redact(&r.output);
                (
                    r.exit_code == Some(0),
                    summarise(&subject, &output, r.exit_code),
                    output,
                )
            }
            Err(e) => (false, format!("Could not run it: {e}"), String::new()),
        };
        let blob = self.keep(redact(&output).as_bytes());
        self.publish(vec![Change::Evidence(Evidence {
            id: new_id(),
            claim_id,
            kind: EvidenceKind::Command,
            level: Level::Rerun,
            passed,
            tree_hash,
            summary,
            subject,
            blob,
            created_at: now(),
        })]);
    }

    fn shown(&mut self, show: Show, before: &str, film: Result<Film, String>) {
        let film = match film {
            Ok(film) => film,
            Err(why) => return (show.on_shown)(Err(why)),
        };
        // Its server may be gone already, which says nothing about the work.
        if !show.proves && !film.passed() {
            return (show.on_shown)(Ok(film.account()));
        }
        let after = self.fingerprint(&show.root);
        let blob = self.keep(&film.to_bytes());
        let mut changes = Vec::new();
        let claim_id = self.claim(show.task_id, &show.claim, &mut changes);
        changes.push(Change::Evidence(Evidence {
            id: new_id(),
            claim_id,
            kind: EvidenceKind::Recording,
            level: Level::Observed,
            passed: film.passed(),
            tree_hash: if after == before { after } else { MOVED.into() },
            summary: redact(&film.summary()),
            subject: match show.proves {
                true => show.claim.clone(),
                false => String::new(),
            },
            blob,
            created_at: now(),
        }));
        self.publish(changes);
        (show.on_shown)(Ok(film.account()));
    }

    fn diff(&self, agent_id: Id, root: &str, from: Millis, to: Millis) -> Diff {
        let mut out = Diff::default();
        for (path, before, after) in self.store.changed(agent_id, from, to).unwrap_or_default() {
            let read = |blob: &str| self.store.blob(blob).unwrap_or_default();
            let shown = Path::new(&path)
                .strip_prefix(root)
                .unwrap_or(Path::new(&path));
            let shown = shown.display().to_string().replace('\\', "/");
            diff::add(
                &mut out,
                &shown,
                before.as_deref().map(read).as_deref(),
                &read(&after),
            );
        }
        out
    }
}

/// What a check that ran says, and whether it passed. `None` when it proves nothing.
fn judge(
    ran: &Ran,
    check: &Check,
    output: &str,
    several: bool,
    steady: bool,
    inside: bool,
) -> (String, Option<bool>) {
    let nothing = |why: &str| (why.to_string(), None);
    let Some(code) = ran.exit_code.filter(|_| check.exit_code_is_reliable) else {
        return nothing("It ran, but the way it was run hides whether it passed");
    };
    if !inside {
        return nothing("It ran on another folder, so it says nothing about this one");
    }
    if several && code != 0 {
        // Nobody can tell which one it was, so none of them keeps an older pass.
        let why = format!("One of the checks in this command failed (exit code {code})");
        return (why, Some(false));
    }
    let summary = summarise(&check.subject, output, Some(code));
    let tests = check.claim == "Tests pass";
    if tests && code == 0 && !some_test_passed(check, output) {
        return nothing("It ran, but its output shows no test that passed");
    }
    if tests && code != 0 && !check.is_last && all_tests_passed(output) {
        return nothing("The tests passed, but something after them failed");
    }
    if check.claim == "Lint is clean" && code == 0 && summary.contains("warning") {
        return (format!("{summary}, so it is not clean"), None);
    }
    if code == 0 && !steady {
        return (
            format!("{summary}, but files changed while it ran"),
            Some(true),
        );
    }
    (summary, Some(code == 0))
}

/// The command as it has to be run from the session's folder. The same check reads the same,
/// however the agent got to the folder.
fn placed(check: &Check, place: Option<&str>, cwd: &str) -> String {
    match place {
        Some("") => check.command.clone(),
        Some(folder) => format!("cd \"{folder}\" && {}", check.command),
        None => format!("cd \"{}\" && {}", cwd.replace('\\', "/"), check.subject),
    }
}

/// The file in the last commit.
fn committed(dir: &Path, file: &Path) -> Option<Vec<u8>> {
    let inside = file
        .strip_prefix(dir)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["show", &format!("HEAD:./{inside}")]);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
    git.output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}
