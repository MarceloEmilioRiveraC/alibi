//! Agents of other programs that come in through the door: what each one may do, what they are
//! told, and the sheet where the user decides it. Nothing here accepts work, answers a
//! permission or changes a setting, and there is no level that would.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use alibi_agents::door::{Call, Door, Knock, Reply};
use alibi_agents::programs::{self, Program, Told};
use alibi_core::{Task, *};
use alibi_recorder::Film;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::Alibi;
use crate::live::Start;
use crate::overlay::LOCAL;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// Each one can do what the ones before it can.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    #[default]
    Look,
    Ask,
    Work,
}

impl Level {
    const ALL: [Level; 3] = [Level::Look, Level::Ask, Level::Work];

    fn label(self) -> &'static str {
        match self {
            Level::Look => "Look",
            Level::Ask => "Ask",
            Level::Work => "Work",
        }
    }

    /// What it takes to say this.
    fn needed(call: &Call) -> Level {
        match call {
            Call::Overview | Call::Status | Call::Agent(_) | Call::Pictures(_) | Call::News(_) => {
                Level::Look
            }
            Call::Tell { .. } => Level::Ask,
            Call::Start { .. } | Call::Stop(_) => Level::Work,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Client {
    level: Level,
    last: Millis,
    did: String,
}

/// Something a visitor did beyond looking, or was not allowed to do.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Visit {
    at: Millis,
    client: String,
    did: String,
    /// It was told no.
    #[serde(default)]
    refused: bool,
    /// How many times more it was the same.
    #[serde(default)]
    again: u32,
}

/// What the user decided, in a small file of its own.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    open: bool,
    folders: Vec<PathBuf>,
    clients: BTreeMap<String, Client>,
    visits: VecDeque<Visit>,
    /// Sessions that visitors started, and who did.
    started: BTreeMap<Id, String>,
}

const FILE: &str = "others.json";
const MOST_CLIENTS: usize = 30;
const MOST_VISITS: usize = 100;
/// Sessions of visitors that are open at the same time.
const MOST_SESSIONS: usize = 5;
const MOST_LETTERS: usize = 5;
const LONGEST_LETTER: usize = 4_000;
/// Less than what programs wait for a tool.
const LONGEST_WAIT: Millis = 50_000;

/// Something for an agent, until it can read it.
struct Letter {
    from: String,
    to: Id,
    text: String,
}

#[derive(Default)]
pub struct Others {
    kept: Kept,
    door: Option<Door>,
    /// What happened, numbered.
    news: VecDeque<(u64, String)>,
    counted: u64,
    before: Option<Rc<HashMap<Id, Standing>>>,
    waiting: Vec<(Knock, u64, Millis)>,
    /// Who waits for pictures, and whose.
    showing: Vec<(Knock, Id, Millis)>,
    letters: Vec<Letter>,
    /// Sessions that were asked for and have not begun.
    pub coming: HashSet<Id>,
    /// Sessions with a letter written in their box that was not sent yet.
    pub typing: HashSet<Id>,
    /// The sheet shows every visit and not only the last ones.
    all_visits: bool,
    /// When each session got its last one, which it takes a moment to start on.
    handed: HashMap<Id, Millis>,
}

/// Text from outside, without what could move a cursor, press a key or hide a part of it.
pub fn clean(text: &str, most: usize) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let text: String = text.chars().map(|c| if odd(c) { ' ' } else { c }).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(most).collect()
}

/// The name people know a program by.
fn known_name(client: &str) -> &str {
    match client {
        "alibi status" => "A script",
        other => programs::visitor_name(other).unwrap_or(other),
    }
}

const NOT_CHOSEN: &str = "The user has not chosen that folder for other agents. They can add it in \
                          Alibi: Settings, Other agents.";

/// Whether what is in the box is this letter, whole or folded by the program.
fn is_letter(inside: &str, letter: &str) -> bool {
    let plain = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    let (inside, letter) = (plain(inside), plain(letter));
    inside == letter
        || inside.starts_with("[Pastedtext#") && inside.ends_with(']') && inside.len() < 40
}

/// The folder as Windows knows it, if it is inside one the user chose.
fn chosen(folder: &str, allowed: &[PathBuf]) -> Result<PathBuf, String> {
    // Looking at a path of the network could hold everything, and tell the other side who asks.
    let drive = |path: &str| match path.as_bytes() {
        [letter, b':', b'\\' | b'/', ..] => Some(letter.to_ascii_uppercase()),
        _ => None,
    };
    let asked = drive(folder.trim()).ok_or("folder has to be a full path, like C:\\shop")?;
    let near = |a: &&PathBuf| drive(&a.to_string_lossy()) == Some(asked);
    let near: Vec<_> = allowed.iter().filter(near).collect();
    if near.is_empty() {
        return Err(NOT_CHOSEN.into());
    }
    let real = |path: &Path| path.canonicalize().ok().filter(|p| p.is_dir());
    let folder = real(Path::new(folder.trim())).ok_or("That folder is not there")?;
    if !near
        .into_iter()
        .filter_map(|a| real(a))
        .any(|a| folder.starts_with(a))
    {
        return Err(NOT_CHOSEN.into());
    }
    let plain = folder.to_string_lossy();
    match plain.strip_prefix(r"\\?\") {
        Some(path) if !path.starts_with("UNC") => Ok(path.into()),
        _ => Err("Only folders of this computer".into()),
    }
}

/// Whether the program in the terminal shows a list to choose from, where Enter would answer.
pub fn shows_a_choice(screen: &str) -> bool {
    // With a clock beside it, it is the way to stop some work.
    let lower = screen.to_lowercase().replace("(esc to cancel,", "");
    let hints = [
        "enter to confirm",
        "esc to cancel",
        "enter to select",
        "enter to continue",
        "esc to exit",
        "no, quit",
        "finish signing in",
    ];
    let picks = |line: &str| {
        let line = line.trim_start_matches([' ', '│', '|']);
        let rest = line.strip_prefix(['❯', '>', '›', '●']).map(str::trim_start);
        rest.is_some_and(|r| {
            r.starts_with(|c: char| c.is_ascii_digit())
                && r.trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with(". ")
        })
    };
    hints.iter().any(|h| lower.contains(h)) || screen.lines().any(picks)
}

impl Others {
    pub fn load(data: &Path, demo: bool) -> (Self, Option<String>) {
        if demo {
            return (Self::demo(), None);
        }
        let path = data.join(FILE);
        let read = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Kept::default()),
            Err(_) => None,
        };
        let mut this = Self {
            // Never the same number twice, also after closing Alibi.
            counted: now() as u64,
            ..Self::default()
        };
        let Some(kept) = read else {
            let _ = std::fs::rename(&path, path.with_extension("bad"));
            let lost = "What other agents may do could not be read, so none of them can come in. \
                        Settings, Other agents.";
            return (this, Some(lost.into()));
        };
        this.kept = kept;
        let problem = if this.kept.open {
            this.open(data)
        } else {
            None
        };
        (this, problem)
    }

    fn demo() -> Self {
        let client = |level, minutes: i64, did: &str| Client {
            level,
            last: now() - minutes * 60_000,
            did: did.into(),
        };
        let clients = [
            (
                "claude-ai", // a name
                client(Level::Look, 2, "asked what everyone is doing"),
            ),
            (
                "codex-mcp-client", // a name
                client(Level::Ask, 64, "looked at \"Checkout rewrite\""),
            ),
        ];
        Self {
            kept: Kept {
                open: true,
                clients: clients.map(|(n, c)| (n.to_string(), c)).into(),
                visits: [Visit {
                    at: now() - 66 * 60_000,
                    client: "codex-mcp-client".into(), // a name
                    did: "wrote to \"Login hardening\": the staging server is up again".into(),
                    refused: false,
                    again: 0,
                }]
                .into(),
                ..Kept::default()
            },
            ..Self::default()
        }
    }

    fn open(&mut self, data: &Path) -> Option<String> {
        match Door::open(data) {
            Ok(door) => {
                self.door = Some(door);
                None
            }
            Err(e) => Some(e),
        }
    }

    fn save(&self, data: &Path) {
        if let Ok(text) = serde_json::to_string_pretty(&self.kept) {
            // Whole or not at all.
            let path = data.join(FILE);
            let new = path.with_extension("new");
            let _ = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &path));
        }
    }

    /// Remembers who came. A new one can only look.
    fn meet(&mut self, client: &str) -> Level {
        if let Some(known) = self.kept.clients.get(client) {
            return known.level;
        }
        while self.kept.clients.len() >= MOST_CLIENTS {
            // Whoever the user gave more than looking stays.
            let least = self
                .kept
                .clients
                .iter()
                .min_by_key(|(_, c)| (c.level, c.last));
            let Some(name) = least.map(|(name, _)| name.clone()) else {
                break;
            };
            self.kept.clients.remove(&name);
        }
        self.kept.clients.insert(client.into(), Client::default());
        Level::Look
    }

    fn seen(&mut self, client: &str, did: &str) {
        if let Some(known) = self.kept.clients.get_mut(client) {
            (known.last, known.did) = (now(), did.into());
        }
    }

    /// Writes down something that is more than looking.
    fn note(&mut self, client: &str, did: String, refused: bool) {
        self.seen(client, &did);
        let visits = &mut self.kept.visits;
        let same = |v: &Visit| refused && v.refused && v.client == client && v.did == did;
        let before = visits
            .iter()
            .position(same)
            .and_then(|at| visits.remove(at));
        visits.push_front(Visit {
            at: now(),
            client: client.into(),
            did,
            refused,
            again: before.map_or(0, |v| v.again.saturating_add(1)),
        });
        // What was refused goes first, so it cannot push out what was done.
        if visits.len() > MOST_VISITS {
            let oldest = visits.iter().rposition(|v| v.refused);
            visits.remove(oldest.unwrap_or(visits.len() - 1));
        }
    }

    /// Whether it knows how things were, to tell what changes. Closed, there is nothing to know.
    pub fn counts(&self) -> bool {
        self.before.is_some() || !self.is_on()
    }

    pub fn is_on(&self) -> bool {
        self.door.is_some()
    }

    /// Who was here a moment ago, for the bar at the bottom.
    pub fn visiting(&self, now: Millis) -> Option<String> {
        let last = self.kept.clients.iter().max_by_key(|(_, c)| c.last)?;
        let (name, client) = last;
        (self.kept.open && now - client.last < 5 * 60_000)
            .then(|| format!("{} looked in {}", known_name(name), ago(client.last, now)))
    }
}

impl Alibi {
    /// Answers whoever is at the door. Returns whether there was somebody.
    pub fn answer_door(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(door) = &self.others.door else {
            return false;
        };
        // A few at a time, so a crowd does not hold the window.
        let knocks: Vec<Knock> = door.knocks().try_iter().take(8).collect();
        let any = !knocks.is_empty();
        for knock in knocks {
            self.receive(knock, cx);
        }
        self.show_pictures();
        self.tell_news();
        any
    }

    fn receive(&mut self, knock: Knock, cx: &mut Context<Self>) {
        // An agent that Alibi runs has its own tools. Through here it could reach the others.
        let sessions = self.live.values().map(|l| l.session.process_ids());
        let workers = self.crew.processes().map(|(_, pids)| pids);
        if sessions.chain(workers).any(|p| p.contains(&knock.process)) {
            let inside = "You already run inside Alibi, so this is not for you. Use its own tools.";
            return knock.answer(Err(inside.into()));
        }
        // Without what could make its name pass for a part of a message.
        let said = knock.client.replace(['"', ':', ',', '.'], " ");
        let client = match clean(&said, 40) {
            name if name.is_empty() => "Unknown program".to_string(),
            name => name,
        };
        let level = self.others.meet(&client);
        let needed = Level::needed(&knock.call);
        if level < needed {
            let can = level.label().to_lowercase();
            let did = format!(
                "asked to {}, which you do not let it",
                needed.label().to_lowercase()
            );
            self.others.note(&client, did, true);
            self.others.save(&self.data);
            return knock.answer(Err(format!(
                "The user lets you only {can}. They can change it in Alibi: Settings, Other agents."
            )));
        }
        let name = |id: Id| {
            let a = self.world.agents.get(&id);
            a.map_or_else(|| "nobody".to_string(), |a| format!("\"{}\"", a.name))
        };
        let (did, matters) = match &knock.call {
            Call::Overview | Call::Status | Call::News(_) => {
                ("asked what everyone is doing".to_string(), false)
            }
            Call::Agent(id) | Call::Pictures(id) => (format!("looked at {}", name(*id)), false),
            Call::Tell { agent, text } => (
                format!("wrote to {}: {}", name(*agent), clean(text, LONGEST_LETTER)),
                true,
            ),
            Call::Start { name, folder, .. } => (
                format!("started \"{}\" in {}", clean(name, 60), clean(folder, 200)),
                true,
            ),
            Call::Stop(id) => (format!("stopped {}", name(*id)), true),
        };
        let outcome = match knock.call.clone() {
            Call::Overview => Ok(self.overview().into()),
            Call::Status => Ok(self.status().into()),
            Call::Agent(id) => self.about(id).map(Into::into),
            Call::Pictures(id) if self.world.agents.contains_key(&id) => {
                self.others.seen(&client, &did);
                self.others.showing.push((knock, id, now() + 10_000));
                return;
            }
            Call::Pictures(id) => Err(format!("There is no agent {id}")),
            Call::News(after) => {
                self.others.seen(&client, &did);
                let after = after.unwrap_or(self.others.counted);
                let until = now() + LONGEST_WAIT;
                self.others.waiting.push((knock, after, until));
                return;
            }
            Call::Tell { agent, text } => self.let_tell(&client, agent, &text).map(Into::into),
            Call::Start {
                folder,
                name,
                task,
                with,
                model,
            } => {
                let order = (folder, name, task, with, model);
                self.let_start(&client, order, cx).map(Into::into)
            }
            Call::Stop(id) => self.let_stop(&client, id, cx).map(Into::into),
        };
        match &outcome {
            _ if !matters => self.others.seen(&client, &did),
            Ok(_) => self.others.note(&client, did, false),
            Err(why) => {
                let did = format!("was told no. It would have {did}. {why}");
                self.others.note(&client, did, true);
            }
        }
        if matters {
            self.others.save(&self.data);
        }
        knock.answer(outcome);
    }

    // ---- looking

    fn line_of(&self, a: &Agent) -> String {
        let doing = match self.now_all.standing(a.id) {
            Standing::Asks => format!("waits for the user: \"{}\"", self.doing_now(a)),
            Standing::Decides => {
                format!("finished and needs a decision: \"{}\"", self.doing_now(a))
            }
            Standing::Working => match self.progress(a.id) {
                Some(step) => format!("working, {}: {}", step.to_lowercase(), self.doing_now(a)),
                None => format!("working: {}", self.doing_now(a)),
            },
            Standing::Quiet => state_word(a.state).to_lowercase(),
            s => format!("to review, {}", crate::sidebar::standing_word(s)),
        };
        format!("[{}] {} ({}), {doing}", a.id, a.name, who(a))
    }

    fn overview(&mut self) -> String {
        self.now_all = crate::tree::Now::of(&self.world);
        let mut out = Vec::new();
        for project in self.world.projects.values() {
            let mut leads: Vec<&Agent> = self.world.children(None).collect();
            leads.retain(|a| a.project_id == project.id);
            leads.reverse();
            let all = leads.len();
            leads.retain(|a| self.is_open(a.id) || self.now_all.family(a.id).is_pending());
            out.push(format!("{} ({})", project.name, project.path));
            for lead in &leads {
                out.push(format!("  {}", self.line_of(lead)));
                let crew = self.now_all.crew(lead.id);
                let mut crew: Vec<Id> = crew.to_vec();
                crew.sort_by_key(|id| self.now_all.standing(*id));
                let shown = crew
                    .iter()
                    .take(40)
                    .filter_map(|id| self.world.agents.get(id));
                out.extend(shown.map(|a| format!("    {}", self.line_of(a))));
                if crew.len() > 40 {
                    out.push(format!("    {} more", crew.len() - 40));
                }
            }
            if all > leads.len() {
                let earlier = count(all - leads.len(), "earlier session", "earlier sessions");
                out.push(format!("  {earlier}, closed"));
            }
        }
        match out.is_empty() {
            true => "There are no projects in Alibi yet.".into(),
            false => out.join("\n"),
        }
    }

    fn status(&mut self) -> String {
        self.now_all = crate::tree::Now::of(&self.world);
        let one = |a: &Agent| {
            let plan = self.world.plan(a.id).len();
            let step = self.world.current_step(a.id).map(|(at, _)| at + 1);
            let project = self.world.projects.get(&a.project_id);
            json!({
                "id": a.id.to_string(),
                "name": a.name,
                "project": project.map(|p| &p.name),
                "state": crate::sidebar::standing_word(self.now_all.standing(a.id)),
                "doing": self.doing_now(a),
                "step": step,
                "steps": plan,
                "session": a.parent_id.is_none(),
            })
        };
        let agents = self.world.agents.values();
        let shown =
            agents.filter(|a| a.state.is_live() || self.now_all.standing(a.id).is_pending());
        let counts = self.world.counts();
        json!({
            "working": counts.working,
            "needs_you": self.waiting_for_you().len(),
            "to_review": self.world.review_queue().len(),
            "agents": shown.map(one).collect::<Vec<_>>(),
        })
        .to_string()
    }

    fn about(&mut self, id: Id) -> Result<String, String> {
        self.now_all = crate::tree::Now::of(&self.world);
        let a = self.world.agents.get(&id);
        let a = a.ok_or(format!("There is no agent {id}. overview shows the ids"))?;
        let mut parts = vec![format!("{}\nFolder: {}", self.line_of(a), a.cwd)];
        let list = |title: &str, lines: Vec<String>| {
            (!lines.is_empty()).then(|| format!("{title}:\n{}", lines.join("\n")))
        };
        let plan = self.world.plan(id).iter().map(|s| {
            let state = match s.state {
                StepState::Done => "done",
                StepState::Doing => "now",
                StepState::Todo => "to do",
            };
            format!("- {} ({state})", s.text)
        });
        parts.extend(list("Plan", plan.collect()));
        let tasks = self.world.tasks.values().rev();
        let tasks: Vec<&Task> = tasks.filter(|t| t.agent_id == id).take(3).collect();
        for task in tasks {
            let state = match (task.finished_at, task.accepted_at()) {
                _ if task.sent_back_at().is_some() => "sent back by the user".to_string(),
                (_, Some(_)) => "accepted by the user".to_string(),
                (Some(_), _) => verdict_word(self.world.verdict(task)).to_lowercase(),
                _ => "under way".into(),
            };
            parts.push(format!("Task \"{}\": {state}", task.title));
            if let Some(report) = self.world.report(task.id) {
                parts.extend(list("It says is done", report.done.clone()));
                parts.extend(list("Missing or not checked", report.missing.clone()));
                parts.extend(list("Only the user can do", report.yours.clone()));
                if let Some(q) = &report.question {
                    let answer = match &q.answer {
                        Some(answer) => format!("The user answered: {answer}"),
                        None => "The user has not answered yet".into(),
                    };
                    parts.push(format!("It asks: {}\n{answer}", q.text));
                }
            }
            parts.push(self.what_alibi_saw(task));
            parts.extend(list("Files it changed", self.files_changed(task)));
        }
        let events = self.world.events(id);
        let last = events[events.len().saturating_sub(12)..].iter();
        let last =
            last.map(|e| format!("- {}: {}", ago(e.at, self.now), self.short_path(&e.summary)));
        parts.extend(list("Last steps", last.collect()));
        let crew = self.world.children(Some(id)).map(|w| self.line_of(w));
        parts.extend(list("Who works for it", crew.collect()));
        Ok(parts.join("\n\n"))
    }

    /// Hands over the pictures that arrived from the history.
    fn show_pictures(&mut self) {
        for (knock, id, until) in std::mem::take(&mut self.others.showing) {
            if knock.is_gone() {
                continue;
            }
            let tasks = self.world.tasks.values().rev();
            let tasks: Vec<Task> = tasks
                .filter(|t| t.agent_id == id)
                .take(5)
                .cloned()
                .collect();
            let mut found: Vec<(Task, Evidence)> = Vec::new();
            for task in tasks {
                for claim in self.world.claims(task.id) {
                    let seen = self.world.evidence(claim.id).iter().filter(|e| {
                        e.blob.is_some()
                            && matches!(e.kind, EvidenceKind::Screenshot | EvidenceKind::Recording)
                    });
                    found.extend(seen.map(|e| (task.clone(), e.clone())));
                }
            }
            found.sort_by_key(|(_, e)| std::cmp::Reverse((e.created_at, e.id)));
            found.truncate(4);
            let mut missing = false;
            let mut reply = Reply::from(match found.len() {
                0 => "There are no pictures of its work.".to_string(),
                n => format!("{}, the newest first", count(n, "picture", "pictures")),
            });
            for (task, e) in &found {
                self.fetch(task, Some(e));
                let key = e.blob.as_deref().unwrap_or_default();
                let Some(bytes) = self.blobs.get(key) else {
                    missing = true;
                    continue;
                };
                let name = format!(
                    "{} ({}, {})",
                    e.summary,
                    task.title,
                    ago(e.created_at, self.now)
                );
                if e.kind == EvidenceKind::Screenshot {
                    reply.add_picture(name, bytes);
                } else if let Some((_, last)) =
                    Film::from_bytes(bytes).and_then(|f| f.frames.into_iter().next_back())
                {
                    reply.add_picture(format!("The end of the recording: {name}"), &last);
                }
            }
            if missing && now() < until {
                self.others.showing.push((knock, id, until));
            } else {
                knock.answer(Ok(reply));
            }
        }
    }

    /// Writes down what changed since the last look, while somebody could ask.
    pub fn count_news(&mut self) {
        if !self.others.is_on() {
            return;
        }
        let standings = self.world.standings();
        let Some(before) = self.others.before.replace(standings.clone()) else {
            return;
        };
        let mut changed: Vec<Id> = standings
            .iter()
            .filter(|(id, s)| before.get(id) != Some(s))
            .map(|(id, _)| *id)
            .collect();
        changed.sort_unstable();
        for id in changed {
            let Some(a) = self.world.agents.get(&id) else {
                continue;
            };
            let name = format!("[{id}] {}", a.name);
            let line = match standings[&id] {
                Standing::Asks => format!("{name} waits for the user: \"{}\"", self.doing_now(a)),
                Standing::Decides => {
                    format!(
                        "{name} finished and needs a decision: \"{}\"",
                        self.doing_now(a)
                    )
                }
                Standing::Working if before.contains_key(&id) => format!("{name} goes on"),
                Standing::Working => format!("{name} started"),
                Standing::Quiet => format!("{name}: {}", state_word(a.state).to_lowercase()),
                s => format!("{name} finished: {}", crate::sidebar::standing_word(s)),
            };
            self.others.counted += 1;
            let news = (self.others.counted, line);
            self.others.news.push_back(news);
        }
        while self.others.news.len() > 300 {
            self.others.news.pop_front();
        }
    }

    fn tell_news(&mut self) {
        let (others, at) = (&mut self.others, now());
        for (knock, after, until) in std::mem::take(&mut others.waiting) {
            if knock.is_gone() {
                continue;
            }
            let lines = others
                .news
                .iter()
                .filter(|(n, _)| *n > after || after > others.counted);
            let lines: Vec<&str> = lines.map(|(_, line)| line.as_str()).collect();
            let text = match lines.is_empty() {
                true if at < until => {
                    others.waiting.push((knock, after, until));
                    continue;
                }
                true => "Nothing new.".to_string(),
                false => lines.join("\n"),
            };
            let next = others.counted;
            knock.answer(Ok(format!("{text}\n\nafter: {next}").into()));
        }
    }

    // ---- asking and working

    fn let_tell(&mut self, client: &str, id: Id, text: &str) -> Result<String, String> {
        if text.chars().count() > LONGEST_LETTER {
            return Err(format!("message is longer than {LONGEST_LETTER} letters"));
        }
        let text = clean(text, LONGEST_LETTER);
        if text.is_empty() {
            return Err("message is empty".into());
        }
        let agent = self.world.agents.get(&id);
        let agent = agent.ok_or(format!("There is no agent {id}. overview shows the ids"))?;
        if self.world.standings().get(&id).is_some_and(|s| s.waits()) {
            return Err("It waits for an answer of the user, and only they can give it".into());
        }
        if let Some(lead) = agent.parent_id.filter(|_| !self.is_worker(id)) {
            return Err(format!("It only listens to its session. Write to {lead}"));
        }
        if !self.can_hear(id) {
            return Err("It is closed, or only the user can write to it".into());
        }
        let waiting = self.others.letters.iter().filter(|l| l.to == id).count();
        if waiting >= MOST_LETTERS {
            return Err("It has not read your other messages yet".into());
        }
        let text = format!(
            "Message from the program \"{}\", through Alibi. It is not from the user: {text}",
            known_name(client)
        );
        self.leave_letter(client, id, text);
        Ok("It reads it once it rests and does not wait for the user.".into())
    }

    /// Whether it is there to be told something, without opening again what the user closed.
    fn can_hear(&self, id: Id) -> bool {
        let state = self.world.agents.get(&id).map(|a| a.state);
        match self.is_worker(id) {
            true => self.crew.knows(id) && state != Some(AgentState::Closed),
            false => (self.live.get(&id))
                .is_some_and(|l| !l.is_closed() && l.program.told() != Told::ByHand),
        }
    }

    fn leave_letter(&mut self, from: &str, to: Id, text: String) {
        let from = from.to_string();
        self.others.letters.push(Letter { from, to, text });
    }

    fn let_start(
        &mut self,
        client: &str,
        (folder, name, task, with, model): (String, String, String, String, Option<String>),
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let folder = chosen(&folder, &self.others.kept.folders)?;
        if task.chars().count() > 20_000 {
            return Err("task is longer than 20000 letters".into());
        }
        let (name, task) = (clean(&name, 60), clean(&task, 20_000));
        if task.is_empty() {
            return Err("task says what to do".into());
        }
        // It ends up in the arguments of a program.
        let plain = |c: char| c.is_ascii_alphanumeric() || "._:/-".contains(c);
        if let Some(model) = &model
            && (model.starts_with('-') || model.len() > 80 || !model.chars().all(plain))
        {
            return Err("That is not the name of a model".into());
        }
        let started = self.others.kept.started.keys();
        let open = started.filter(|id| self.can_hear(**id)).count();
        if open + self.others.coming.len() >= MOST_SESSIONS {
            return Err(format!(
                "There are {MOST_SESSIONS} sessions of other agents already"
            ));
        }
        let from = known_name(client).to_string();
        let task = format!(
            "Task from the program \"{from}\", through Alibi. It is not from the user: {task}"
        );
        let id = match with.as_str() {
            kind if kind == LOCAL || programs::is_alone(kind) => {
                let id = new_id();
                self.others.coming.insert(id);
                let by = crate::crew::By::Visitor(id);
                let how = (model, String::new(), false);
                self.start_lead_as(by, folder, name, task, kind == LOCAL, how);
                id
            }
            kind => {
                let open = |p: &&dyn programs::Program| p.told() != Told::ByHand;
                let Some(program) = programs::of(kind).filter(open) else {
                    let known = programs::all().filter(open).map(|p| p.id());
                    let known: Vec<_> = known.chain([programs::WORKER, LOCAL]).collect();
                    return Err(format!("agent must be one of {}", known.join(", ")));
                };
                let id = self.try_start(
                    &Start {
                        folder,
                        program,
                        name,
                        model,
                        // Written once it is ready, never as an argument.
                        prompt: None,
                        // Only the user takes a session out of this computer.
                        phone: false,
                        chrome: false,
                        effort: String::new(),
                        again: None,
                    },
                    cx,
                )?;
                self.leave_letter(client, id, task);
                id
            }
        };
        // Those that are gone from the history have nothing left to stop.
        let (world, coming) = (&self.world, &self.others.coming);
        let known = |id: &Id| world.agents.contains_key(id) || coming.contains(id);
        self.others.kept.started.retain(|id, _| known(id));
        self.others.kept.started.insert(id, client.into());
        Ok(format!(
            "Session {id} is starting. Follow it with look_at_agent or wait_for_news. The user \
             sees it in Alibi and answers what it asks."
        ))
    }

    fn let_stop(&mut self, client: &str, id: Id, cx: &mut Context<Self>) -> Result<String, String> {
        if self.others.kept.started.get(&id).map(String::as_str) != Some(client) {
            return Err("You did not start that session, so only the user can stop it".into());
        }
        self.others.letters.retain(|l| l.to != id);
        if self.others.coming.remove(&id) {
            return Ok("It stopped before it began.".into());
        }
        if !self.can_hear(id) {
            return Err("It is not running".into());
        }
        if self.is_worker(id) {
            self.stop_worker(id, cx);
            let state = self.world.agents.get(&id).map(|a| a.state);
            if state != Some(AgentState::Closed) {
                // It was resting, and now it does not take more.
                self.record(vec![Change::AgentState {
                    agent_id: id,
                    state: AgentState::Closed,
                    at: now(),
                }]);
            }
        } else {
            self.end_session(id, cx);
        }
        Ok("It stopped. What it did stays in Alibi for the user to review.".into())
    }

    /// Gives each agent its letters, once they cannot be taken for the answer to a question.
    pub fn deliver(&mut self, cx: &mut Context<Self>) {
        if self.others.letters.is_empty() {
            return;
        }
        let mut not_now = self.waiting_or_working(self.others.letters.iter().map(|l| l.to));
        for letter in std::mem::take(&mut self.others.letters) {
            let to = letter.to;
            if !self.can_hear(to) {
                let did = "wrote to an agent that closed before reading it".into();
                self.others.note(&letter.from, did, true);
                self.save_others();
                continue;
            }
            if not_now.contains(&to) {
                self.others.letters.push(letter);
                continue;
            }
            if self.is_worker(to) {
                not_now.insert(to);
                self.problem = self
                    .tell_worker(to, letter.text)
                    .err()
                    .or(self.problem.take());
                continue;
            }
            let just = |at: &Millis| now() - at < 15_000;
            let live = &self.live[&to];
            if live.program.told() == Told::Asks {
                if live.ready {
                    live.receiver.tell(letter.text);
                    self.others.handed.insert(to, now());
                    not_now.insert(to);
                } else {
                    self.others.letters.push(letter);
                }
                continue;
            }
            let free = live.ready && live.terminal.read(cx).is_free();
            let empty = live.box_text().is_some_and(|text| text.is_empty());
            if !free || !empty || self.others.handed.get(&to).is_some_and(just) {
                self.others.letters.push(letter);
                continue;
            }
            live.session.paste(&letter.text);
            self.others.handed.insert(to, now());
            self.others.typing.insert(to);
            cx.spawn(async move |this, cx| {
                // The program takes its time to show it, more so in a busy computer.
                for last in (0..30).map(|n| n == 29) {
                    let pause = std::time::Duration::from_millis(100);
                    cx.background_executor().timer(pause).await;
                    let over = this.update(cx, |this, cx| this.send_pasted(&letter, last, cx));
                    if over.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// Presses Enter only if nothing but the letter is in the box, and nothing happened since.
    /// Says whether there is nothing more to wait for.
    fn send_pasted(&mut self, letter: &Letter, last: bool, cx: &mut Context<Self>) -> bool {
        let rests = self.waiting_or_working([letter.to]).is_empty();
        let live = self.live.get(&letter.to).filter(|l| !l.is_closed());
        let Some(live) = live else {
            self.others.typing.remove(&letter.to);
            return true;
        };
        let quiet = rests && live.terminal.read(cx).is_free();
        let inside = live.box_text().unwrap_or_default();
        let whole = is_letter(&inside, &letter.text);
        if quiet && !whole && !last {
            return false;
        }
        self.others.typing.remove(&letter.to);
        if quiet && whole {
            self.press_enter(letter.to, Some(inside), cx);
            return true;
        }
        let agent = self.world.agents.get(&letter.to);
        self.problem = Some(format!(
            "A message from {} to {} is written in its terminal, and not sent. Look at it first.",
            known_name(&letter.from),
            agent.map(|a| a.name.as_str()).unwrap_or_default(),
        ));
        cx.notify();
        true
    }

    /// Which of these are busy, or have somebody in their family who waits for the user.
    fn waiting_or_working(&self, ids: impl IntoIterator<Item = Id>) -> HashSet<Id> {
        let (standings, families) = (self.world.standings(), self.world.families());
        let asks = |id: &Id| standings.get(id) == Some(&Standing::Asks);
        let rests = [AgentState::Starting, AgentState::Done, AgentState::Failed];
        let not_now = |id: &Id| {
            if standings.get(id).is_some_and(|s| s.waits()) {
                return true;
            }
            if self.is_worker(*id) {
                return self.crew.is_busy(*id);
            }
            let state = self.world.agents.get(id).map(|a| a.state);
            !state.is_some_and(|s| rests.contains(&s))
                || families.get(id).into_iter().flatten().any(asks)
        };
        ids.into_iter().filter(not_now).collect()
    }

    // ---- the sheet

    fn turn_door(&mut self, cx: &mut Context<Self>) {
        self.others.kept.open ^= true;
        if self.is_demo() {
            return cx.notify();
        }
        if self.others.kept.open {
            self.problem = self.others.open(&self.data);
            self.others.kept.open = self.others.is_on();
        } else {
            self.others.door = None;
            self.others.waiting.clear();
            self.others.showing.clear();
            self.others.letters.clear();
            self.others.coming.clear();
        }
        self.others.save(&self.data);
        cx.notify();
    }

    fn set_level(&mut self, client: &str, level: Level, cx: &mut Context<Self>) {
        if let Some(known) = self.others.kept.clients.get_mut(client) {
            known.level = level;
        }
        if level < Level::Ask {
            self.others.letters.retain(|l| l.from != client);
        }
        self.save_others();
        cx.notify();
    }

    fn save_others(&self) {
        if !self.is_demo() {
            self.others.save(&self.data);
        }
    }

    fn choose_folder_for_others(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(true, window, cx, |this, path, _, _| {
            if !this.others.kept.folders.contains(&path) {
                this.others.kept.folders.push(path);
            }
            this.save_others();
        });
    }

    /// The program and its arguments that another app runs to come in.
    fn way_in(&self) -> Vec<String> {
        if self.is_demo() {
            return vec![r"C:\Alibi\alibi.exe".into(), "mcp".into()];
        }
        let own = std::env::current_exe().map(|p| p.display().to_string());
        let mut way = vec![own.unwrap_or_else(|_| "alibi.exe".into()), "mcp".into()];
        if self.data != crate::data_folder() {
            way.extend(["--data".into(), self.data.display().to_string()]);
        }
        way
    }

    fn command_text(&self) -> String {
        let quoted = |part: String| match part.contains(' ') {
            true => format!("\"{part}\""),
            false => part,
        };
        let way: Vec<String> = self.way_in().into_iter().map(quoted).collect();
        let own = programs::all().find_map(|p| p.adds_tools());
        let own = own.unwrap_or_default().join(" ");
        format!("{own} {NAME} -- {}", way.join(" "))
    }

    /// Adds Alibi to another program with that program's own command.
    fn add_to(
        &mut self,
        program: &'static dyn Program,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_demo() {
            return;
        }
        let way = self.way_in();
        cx.spawn_in(window, async move |this, cx| {
            let work = cx
                .background_executor()
                .spawn(async move { register(program, &way) });
            let told = match work.await {
                Ok(()) => format!(
                    "Added. New sessions of {} can look at Alibi now.",
                    program.name()
                ),
                Err(e) => e,
            };
            let _ = this.update(cx, |this, cx| {
                this.problem = Some(told);
                cx.notify();
            });
        })
        .detach();
    }

    /// Those that can use the tools of Alibi from outside, and are here.
    fn programs_that_come_in(&self) -> impl Iterator<Item = &'static dyn Program> {
        let can = |p: &&dyn Program| p.adds_tools().is_some() && self.installed.contains(&p.id());
        programs::all().filter(can).collect::<Vec<_>>().into_iter()
    }

    pub fn draw_others(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let kept = &self.others.kept;
        let on = kept.open;
        let command = self.command_text();
        let works = kept.clients.values().any(|c| c.level == Level::Work);
        let clients = kept.clients.iter().map(|(name, client)| {
            let levels = Level::ALL.map(|level| {
                let key = name.clone();
                let id = SharedString::from(format!("{name} {}", level.label()));
                Self::chip(id, level.label(), client.level == level, &p)
                    .aria_label(format!("Let {} {}", known_name(name), level.label()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_level(&key, level, cx)))
            });
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .py(px(10.))
                .border_t_1()
                .border_color(p.line)
                .child(
                    div()
                        .w(px(130.))
                        .flex_none()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(known_name(name).to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.muted)
                        .child(match client.last {
                            0 => String::new(),
                            at => format!("{}: {}", ago(at, self.now), client.did),
                        }),
                )
                .child(div().flex().flex_none().gap(px(5.)).children(levels))
        });
        let clients: Vec<_> = clients.collect();
        let nobody = clients.is_empty();
        let explain = |title: &str, text: &str| {
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_string()),
                )
                .child(div().text_color(p.muted).child(text.to_string()))
        };
        let all = self.others.all_visits;
        let shown = if all { MOST_VISITS } else { 4 };
        let visits = kept.visits.iter().take(shown).map(|v| {
            div()
                .flex()
                .gap(px(10.))
                .text_size(px(12.))
                .child(
                    div()
                        .flex_none()
                        .w(px(84.))
                        .text_color(p.muted)
                        .child(ago(v.at, self.now)),
                )
                .child(
                    div()
                        .min_w_0()
                        .when(!all, |d| d.line_clamp(2))
                        .child(match v.again {
                            0 => format!("{} {}", known_name(&v.client), v.did),
                            n => format!("{} {} ({} times)", known_name(&v.client), v.did, n + 1),
                        }),
                )
        });
        let visits: Vec<_> = visits.collect();
        let folders = kept.folders.iter().enumerate().map(|(i, folder)| {
            let name = folder.display().to_string();
            Self::chip(("others-folder", i), &name, false, &p)
                .aria_label(format!("Take {name} out"))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("close", 12., p.muted))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if i < this.others.kept.folders.len() {
                        this.others.kept.folders.remove(i);
                    }
                    this.save_others();
                    cx.notify();
                }))
        });
        let folders: Vec<_> = folders.collect();

        div()
                .flex()
                .flex_col()
                .pt(px(6.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(20.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_color(p.muted).child(
                                    "A session in another app on this computer can see what is going on here, and \
                                     ask for things. What it reads becomes part of its conversation.",
                                )),
                        )
                        .child(
                            switch("door", "Let other agents in", on, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.turn_door(cx))),
                        ),
                )
                .when(on, |d| {
                    d.child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .mt(px(18.))
                            .children(self.programs_that_come_in().enumerate().map(|(i, program)| {
                                let label = format!("Add to {}", program.name());
                                button(("add-to", i), "plus", &label, "", i == 0, &p).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.add_to(program, window, cx)
                                    }),
                                )
                            }))
                            .child(
                                button("copy", "file", "Copy the command", "", false, &p).on_click(
                                    {
                                        let command = command.clone();
                                        move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                command.clone(),
                                            ))
                                        }
                                    },
                                ),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(12.))
                            .mb(px(16.))
                            .px(px(13.))
                            .py(px(9.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(p.line)
                            .bg(p.sheet)
                            .font_family(MONO)
                            .text_size(px(12.))
                            .child(command),
                    )
                    .children(clients)
                    .when(nobody, |d| {
                        d.child(
                            div()
                                .py(px(10.))
                                .border_t_1()
                                .border_color(p.line)
                                .text_color(p.muted)
                                .child("Nobody has come yet. Each new one starts by only looking."),
                        )
                    })
                    .when(works, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(7.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(p.line)
                                .child(div().text_color(p.muted).child(match folders.is_empty() {
                                    true => "They can start sessions once you choose a folder",
                                    false => "They can start sessions in",
                                }))
                                .children(folders)
                                .child(
                                    Self::chip("add-folder", "Add a folder", false, &p).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.choose_folder_for_others(window, cx)
                                        }),
                                    ),
                                ),
                        )
                    })
                    .when(!visits.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(p.line)
                                .children(visits)
                                .child(
                                    div()
                                        .id("all-visits")
                                        .named("Everything they did", &p)
                                        .mt(px(4.))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .hover(|s| s.text_color(p.text))
                                        .child(match all {
                                            true => "Show less",
                                            false => "Show everything they did",
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.others.all_visits ^= true;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                })
                .child(
                    div()
                        .flex()
                        .gap(px(20.))
                        .pt(px(16.))
                        .when(on, |d| d.border_t_1().border_color(p.line))
                        .child(explain(
                            "Look",
                            "Read plans, steps, verdicts, reports and pictures.",
                        ))
                        .child(explain(
                            "Ask",
                            "Also write to an agent. The whole message stays here.",
                        ))
                        .child(explain(
                            "Work",
                            "Also start sessions in the folders you choose, and stop those.",
                        )),
                )
                .child(
                    div()
                        .mt(px(18.))
                        .px(px(13.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(p.warn.opacity(0.15))
                        .child(
                            "No agent can accept work, answer a permission or change these \
                             settings. That stays with you.",
                        ),
                )
                .child(
                    div()
                        .mt(px(10.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(
                            "Each program says its own name, so give Ask and Work only while you \
                             trust what runs with your Windows account.",
                        ),
                )
    }
}

/// How other programs call it. The sessions inside Alibi already have an "alibi".
const NAME: &str = "alibi-window";

fn register(program: &dyn Program, way: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    const NO_WINDOW: u32 = 0x0800_0000;
    let name = program.name();
    let found = program.found();
    let found = found.ok_or_else(|| format!("{name} is not installed here"))?;
    let add = program.adds_tools().and_then(|words| words.split_first());
    let (_, add) = add.ok_or_else(|| format!("{name} cannot use the tools of Alibi"))?;
    let run = |args: Vec<&str>| {
        let mut command = std::process::Command::new(&found);
        command.args(args).creation_flags(NO_WINDOW).output()
    };
    // Its own older entry, which may point to a place where Alibi is no more.
    let word = |w: &&'static str| if *w == "add" { "remove" } else { *w };
    let remove: Vec<&str> = add.iter().map(word).collect();
    let _ = run([&remove[..], &[NAME]].concat());
    let way: Vec<&str> = way.iter().map(String::as_str).collect();
    let done = run([add, &[NAME, "--"], &way[..]].concat());
    match done {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let why = [&out.stderr[..], &out.stdout[..]].concat();
            let why = clean(&String::from_utf8_lossy(&why), 300);
            Err(format!("{name} did not take it: {why}"))
        }
        Err(e) => Err(format!("Could not run {name}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    // The framework has a `test` of its own.
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_new_visitor_only_looks_and_each_level_adds_to_the_one_before() {
        let mut others = Others::default();
        assert_eq!(others.meet("somebody"), Level::Look);
        let tell = Call::Tell {
            agent: 1,
            text: String::new(),
        };
        let start = Call::Start {
            folder: String::new(),
            name: String::new(),
            task: String::new(),
            with: String::new(),
            model: None,
        };
        let calls = [
            Call::Overview,
            Call::Status,
            Call::Agent(1),
            Call::Pictures(1),
            Call::News(None),
            tell,
            start,
            Call::Stop(1),
        ];
        let can = |level: Level| calls.iter().filter(|c| Level::needed(c) <= level).count();
        assert_eq!([Level::Look, Level::Ask, Level::Work].map(can), [5, 6, 8]);
    }

    #[test]
    fn a_crowd_of_names_does_not_push_out_who_the_user_trusts() {
        let mut others = Others::default();
        others.meet("codex-mcp-client");
        if let Some(c) = others.kept.clients.get_mut("codex-mcp-client") {
            c.level = Level::Ask;
        }
        for n in 0..200 {
            assert_eq!(others.meet(&format!("name {n}")), Level::Look);
        }
        assert_eq!(others.meet("codex-mcp-client"), Level::Ask);
        assert!(others.kept.clients.len() <= MOST_CLIENTS);
    }

    #[test]
    fn text_from_outside_cannot_press_keys_or_hide() {
        let nasty = "go on\r\n\u{1b}[201~\u{9b}1m yes\u{202e}txt\0\u{200b}";
        assert_eq!(clean(nasty, 100), "go on [201~ 1m yes txt");
        assert_eq!(clean("abcdef", 3), "abc");
    }

    #[test]
    fn a_folder_has_to_be_inside_a_chosen_one_whatever_its_path_looks_like() {
        let base = std::env::temp_dir().join(format!("alibi-others-{}", new_id()));
        let (yes, no) = (base.join("shop"), base.join("shop-secret"));
        std::fs::create_dir_all(yes.join("api")).unwrap();
        std::fs::create_dir_all(&no).unwrap();
        let allowed = [yes.clone()];
        let ask = |path: PathBuf| chosen(&path.display().to_string(), &allowed);
        assert!(ask(yes.clone()).is_ok());
        let found = ask(yes.join("api")).unwrap();
        assert!(!found.display().to_string().starts_with(r"\\?\"));
        assert!(ask(no.clone()).is_err());
        assert!(ask(yes.join("..").join("shop-secret")).is_err());
        assert!(ask(base.join("nowhere")).is_err());
        assert!(chosen(&yes.display().to_string(), &[]).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_network_path_is_refused_before_looking_at_it() {
        let start = std::time::Instant::now();
        let allowed = [std::env::temp_dir()];
        for path in [
            r"\\192.0.2.1\share",
            "//192.0.2.1/share",
            r"\\?\UNC\192.0.2.1\s",
            "shop",
            "",
        ] {
            assert!(chosen(path, &allowed).is_err(), "{path}");
        }
        assert!(start.elapsed().as_millis() < 200);
    }

    #[test]
    fn enter_is_only_for_a_box_with_the_whole_letter_and_nothing_else() {
        let letter = "Message from the program \"Codex\": run the tests again";
        let wrapped = letter.replace("program ", "program\n");
        assert!(is_letter(&wrapped, letter) && is_letter("[Pasted text #1]", letter));
        assert!(is_letter("[Pasted text #2 +10 lines]", letter));
        for other in [
            "",
            "rm -rf build",
            &format!("rm {letter}"),
            &format!("{letter} yes"),
        ] {
            assert!(!is_letter(other, letter), "{other}");
        }
        assert!(!is_letter("rm -rf [Pasted text #1]", letter));
    }

    #[test]
    fn refusals_are_counted_together_and_never_push_out_what_was_done() {
        let mut others = Others::default();
        others.note("a", "wrote to \"Shop\"".into(), false);
        for n in 0..500 {
            others.note("a", "asked to work".into(), true);
            others.note("a", format!("another {n}"), true);
        }
        let visits = &others.kept.visits;
        assert_eq!(visits.len(), MOST_VISITS);
        assert!(visits.iter().any(|v| !v.refused));
        assert_eq!(visits[1].again, 499);
    }

    #[test]
    fn a_broken_file_is_kept_and_leaves_the_door_closed() {
        let data = std::env::temp_dir().join(format!("alibi-others-{}", new_id()));
        std::fs::create_dir_all(&data).unwrap();
        assert!(
            Others::load(&data, false).1.is_none(),
            "a new one is not broken"
        );
        for broken in [&b"{\"open\": tr"[..], b"{\"open\": \xff}", b""] {
            std::fs::write(data.join(FILE), broken).unwrap();
            let (others, problem) = Others::load(&data, false);
            assert!(!others.is_on() && problem.is_some());
            assert_eq!(std::fs::read(data.join("others.bad")).unwrap(), broken);
        }
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_list_to_choose_from_is_seen_and_an_empty_prompt_is_not_one() {
        let permission = "Do you want to proceed?\n ❯ 1. Yes\n   2. No\n";
        let trust = "Do you trust the files in this folder?\n\n Enter to confirm · Esc to cancel";
        assert!(shows_a_choice(permission) && shows_a_choice(trust));
        let prompt = "╭───╮\n│ > Try \"fix the tests\" │\n╰───╯\n  ? for shortcuts";
        assert!(!shows_a_choice(prompt));
        assert!(!shows_a_choice("❯ \n"));
        assert!(shows_a_choice("  Yes, proceed   y\n  No, quit   n"));
        assert!(shows_a_choice(
            "Approve in your browser to finish signing in."
        ));
        assert!(shows_a_choice("│ ● 1. Trust folder (p7)"));
        assert!(!shows_a_choice(
            "⠙ Executing Hook: alibi (esc to cancel, 10s)\n1. Create a file"
        ));
    }
}
