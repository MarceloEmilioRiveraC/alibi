//! Agents of other programs that come in through the door: what each one may do, what they are
//! told, and the sheet where the user decides it. Nothing here accepts work, answers a
//! permission or changes a setting, and there is no level that would.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use alibi_agents::door::{Call, Door, Knock, Reply};
use alibi_core::{Task, *};
use alibi_recorder::Film;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::Alibi;
use crate::live::Start;
use crate::overlay::Overlay;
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
/// Less than what programs wait for a tool.
const LONGEST_WAIT: Millis = 50_000;

/// Something for a session with a terminal, until it can read it.
pub struct Letter {
    pub to: Id,
    pub text: String,
}

#[derive(Default)]
pub struct Others {
    kept: Kept,
    door: Option<Door>,
    /// What happened, numbered.
    news: VecDeque<(u64, String)>,
    counted: u64,
    before: Option<HashMap<Id, Standing>>,
    waiting: Vec<(Knock, u64, Millis)>,
    /// Who waits for pictures, and whose.
    showing: Vec<(Knock, Id, Millis)>,
    pub letters: Vec<Letter>,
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
        "claude-code" => "Claude Code",
        "claude-ai" => "Claude Desktop",
        "codex-mcp-client" => "Codex",
        "alibi status" => "A script",
        other => other,
    }
}

/// The folder as Windows knows it, if it is inside one the user chose.
fn chosen(folder: &str, allowed: &[PathBuf]) -> Result<PathBuf, String> {
    let real = |path: &Path| path.canonicalize().ok().filter(|p| p.is_dir());
    let folder = real(Path::new(folder.trim())).ok_or("That folder is not there")?;
    let inside = allowed.iter().filter_map(|a| real(a));
    if !inside.into_iter().any(|a| folder.starts_with(a)) {
        return Err(
            "The user has not chosen that folder for other agents. They can add it in Alibi: \
             Settings, Other agents."
                .into(),
        );
    }
    let plain = folder.to_string_lossy();
    match plain.strip_prefix(r"\\?\") {
        Some(path) if !path.starts_with("UNC") => Ok(path.into()),
        _ => Err("Only folders of this computer".into()),
    }
}

/// Whether the program in the terminal shows a list to choose from, where Enter would answer.
pub fn shows_a_choice(screen: &str) -> bool {
    let lower = screen.to_lowercase();
    let hints = [
        "enter to confirm",
        "esc to cancel",
        "enter to select",
        "esc to exit",
    ];
    let picks = |line: &str| {
        let line = line.trim_start_matches([' ', '│', '|']);
        let rest = line.strip_prefix(['❯', '>', '›']).map(str::trim_start);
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
        let text = std::fs::read_to_string(data.join(FILE)).unwrap_or_default();
        let mut this = Self {
            kept: serde_json::from_str(&text).unwrap_or_default(),
            ..Self::default()
        };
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
                "claude-ai",
                client(Level::Look, 2, "asked what everyone is doing"),
            ),
            (
                "codex-mcp-client",
                client(Level::Ask, 64, "looked at \"Checkout rewrite\""),
            ),
        ];
        Self {
            kept: Kept {
                open: true,
                clients: clients.map(|(n, c)| (n.to_string(), c)).into(),
                visits: [Visit {
                    at: now() - 66 * 60_000,
                    client: "codex-mcp-client".into(),
                    did: "wrote to \"Login hardening\": the staging server is up again".into(),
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
            let _ = std::fs::write(data.join(FILE), text);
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

    fn note(&mut self, client: &str, did: String, matters: bool) {
        let at = now();
        if let Some(known) = self.kept.clients.get_mut(client) {
            (known.last, known.did) = (at, did.clone());
        }
        if matters {
            let client = client.into();
            self.kept.visits.push_front(Visit { at, client, did });
            self.kept.visits.truncate(MOST_VISITS);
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
        let can = client.level.label().to_lowercase();
        (self.kept.open && now - client.last < 5 * 60_000)
            .then(|| format!("{} was here, can {can}", known_name(name)))
    }
}

impl Alibi {
    /// Answers whoever is at the door. Returns whether there was somebody.
    pub fn answer_door(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(door) = &self.others.door else {
            return false;
        };
        let knocks: Vec<Knock> = door.knocks().try_iter().collect();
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
        let client = match clean(&knock.client, 40) {
            name if name.is_empty() => "Unknown program".to_string(),
            name => name,
        };
        let level = self.others.meet(&client);
        let needed = Level::needed(&knock.call);
        if level < needed {
            let can = level.label().to_lowercase();
            let did = format!("was not allowed to {}", needed.label().to_lowercase());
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
                format!("wrote to {}: {}", name(*agent), clean(text, 300)),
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
                self.others.note(&client, did, matters);
                self.others.showing.push((knock, id, now() + 10_000));
                return;
            }
            Call::Pictures(id) => Err(format!("There is no agent {id}")),
            Call::News(after) => {
                self.others.note(&client, did, matters);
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
        let did = match &outcome {
            Err(why) if matters => format!("asked and was refused: {did}. {why}"),
            _ => did,
        };
        self.others.note(&client, did, matters);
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
            let state = match (task.finished_at, task.reviewed_at) {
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
            let lines = others.news.iter().filter(|(n, _)| *n > after);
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
        let text = clean(text, 8_000);
        if text.is_empty() {
            return Err("message is empty".into());
        }
        let agent = self.world.agents.get(&id).cloned();
        let agent = agent.ok_or(format!("There is no agent {id}. overview shows the ids"))?;
        let standings = self.world.standings();
        let waits = |id: &Id| standings.get(id).is_some_and(|s| s.waits());
        if waits(&id) {
            return Err("It waits for an answer of the user, and only they can give it".into());
        }
        let text = format!(
            "Message from the program \"{}\", through Alibi. It is not from the user: {text}",
            known_name(client)
        );
        if self.is_worker(id) {
            if !self.crew.knows(id) {
                return Err("It is closed. Only the user can open it again".into());
            }
            self.tell_worker(id, text)?;
        } else {
            if let Some(lead) = agent.parent_id {
                return Err(format!("It only listens to its session. Write to {lead}"));
            }
            if self.session_of(id).is_none() {
                return Err("It is closed. Only the user can open it again".into());
            }
            self.leave_letter(id, text)?;
        }
        Ok("It reads it when it ends its current turn.".into())
    }

    fn leave_letter(&mut self, to: Id, text: String) -> Result<(), String> {
        let waiting = self.others.letters.iter().filter(|l| l.to == to).count();
        if waiting >= MOST_LETTERS {
            return Err("It has not read your other messages yet".into());
        }
        self.others.letters.push(Letter { to, text });
        Ok(())
    }

    fn let_start(
        &mut self,
        client: &str,
        (folder, name, task, with, model): (String, String, String, String, Option<String>),
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let folder = chosen(&folder, &self.others.kept.folders)?;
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
        if started.filter(|id| self.is_open(**id)).count() >= MOST_SESSIONS {
            return Err(format!(
                "There are {MOST_SESSIONS} sessions of other agents already"
            ));
        }
        let from = known_name(client).to_string();
        let task = format!("Task from the program \"{from}\", through Alibi: {task}");
        let id = match with.as_str() {
            "claude" => {
                let id = self.try_start(
                    &Start {
                        folder,
                        name,
                        model,
                        // Written once it is ready, never as an argument.
                        prompt: None,
                        again: None,
                    },
                    cx,
                )?;
                self.leave_letter(id, task)?;
                id
            }
            "codex" | "local" => {
                let id = new_id();
                self.start_lead_as(Some(id), folder, name, task, with == "local", model);
                id
            }
            _ => return Err("agent must be claude, codex or local".into()),
        };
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
        if self.is_worker(id) {
            self.stop_worker(id, cx);
        } else {
            self.end_session(id, cx);
        }
        Ok("It stopped. What it did stays in Alibi for the user to review.".into())
    }

    /// Gives each session its letters once Enter cannot mean anything but "send".
    pub fn deliver(&mut self, cx: &mut Context<Self>) {
        if self.others.letters.is_empty() {
            return;
        }
        let standings = self.world.standings();
        let families = self.world.families();
        for letter in std::mem::take(&mut self.others.letters) {
            let Some(live) = self.live.get(&letter.to).filter(|l| !l.is_closed()) else {
                continue;
            };
            let family = families.get(&letter.to).into_iter().flatten();
            let asks = family
                .chain([&letter.to])
                .any(|id| standings.get(id) == Some(&Standing::Asks));
            let state = self.world.agents.get(&letter.to).map(|a| a.state);
            let rests = matches!(
                state,
                Some(AgentState::Starting | AgentState::Done | AgentState::Failed)
            );
            let free = live.terminal.read(cx).is_free();
            let just = |at: &Millis| now() - at < 15_000;
            let busy = self.others.handed.get(&letter.to).is_some_and(just);
            if busy
                || !live.ready
                || !rests
                || asks
                || !free
                || shows_a_choice(&live.session.screen())
            {
                self.others.letters.push(letter);
                continue;
            }
            let session = live.session.clone();
            session.paste(&letter.text);
            self.others.handed.insert(letter.to, now());
            cx.spawn(async move |_, cx| {
                let pause = std::time::Duration::from_millis(200);
                cx.background_executor().timer(pause).await;
                if !shows_a_choice(&session.screen()) {
                    session.write(b"\r");
                }
            })
            .detach();
        }
    }

    // ---- the sheet

    pub fn open_others(&mut self, cx: &mut Context<Self>) {
        self.overlay = Some(Overlay::Others);
        cx.notify();
    }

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
        }
        self.others.save(&self.data);
        cx.notify();
    }

    fn set_level(&mut self, client: &str, level: Level, cx: &mut Context<Self>) {
        if let Some(known) = self.others.kept.clients.get_mut(client) {
            known.level = level;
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
        let own = std::env::current_exe().map(|p| p.display().to_string());
        let mut way = vec![own.unwrap_or_else(|_| "alibi.exe".into()), "mcp".into()];
        if self.data != crate::data_folder() && !self.is_demo() {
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
        format!("claude mcp add -s user {NAME} -- {}", way.join(" "))
    }

    /// Adds Alibi to another program with that program's own command.
    fn add_to(&mut self, program: &'static str, window: &mut Window, cx: &mut Context<Self>) {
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
                    if program == "claude" {
                        "Claude Code"
                    } else {
                        "Codex"
                    }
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
        let visits = kept.visits.iter().take(4).map(|v| {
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
                .child(div().min_w_0().line_clamp(2).child(format!(
                    "{} {}",
                    known_name(&v.client),
                    v.did
                )))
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

        div().size_full().child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .p(px(26.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(20.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Self::sheet_title("Let other agents in"))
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
                            .child(
                                button("to-claude", "plus", "Add to Claude Code", "", true, &p)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_to("claude", window, cx)
                                    })),
                            )
                            .child(
                                button("to-codex", "plus", "Add to Codex", "", false, &p).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.add_to("codex", window, cx)
                                    }),
                                ),
                            )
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
                                .children(visits),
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
                            "Also write to an agent. You see every message.",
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
                .overflow_y_scrollbar(),
        )
    }
}

/// How other programs call it. The sessions inside Alibi already have an "alibi".
const NAME: &str = "alibi-window";

fn register(program: &str, way: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    const NO_WINDOW: u32 = 0x0800_0000;
    let found = alibi_agents::find(program);
    let found = found.ok_or_else(|| format!("{program} is not installed here"))?;
    let scope: &[&str] = if program == "claude" {
        &["-s", "user"]
    } else {
        &[]
    };
    let run = |args: Vec<&str>| {
        let mut command = std::process::Command::new(&found);
        command.args(args).creation_flags(NO_WINDOW).output()
    };
    // Its own older entry, which may point to a place where Alibi is no more.
    let _ = run([&["mcp", "remove"], scope, &[NAME]].concat());
    let way: Vec<&str> = way.iter().map(String::as_str).collect();
    let done = run([&["mcp", "add"], scope, &[NAME, "--"], &way[..]].concat());
    match done {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let why = [&out.stderr[..], &out.stdout[..]].concat();
            let why = clean(&String::from_utf8_lossy(&why), 300);
            Err(format!("{program} did not take it: {why}"))
        }
        Err(e) => Err(format!("Could not run {program}: {e}")),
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
    fn a_list_to_choose_from_is_seen_and_an_empty_prompt_is_not_one() {
        let permission = "Do you want to proceed?\n ❯ 1. Yes\n   2. No\n";
        let trust = "Do you trust the files in this folder?\n\n Enter to confirm · Esc to cancel";
        assert!(shows_a_choice(permission) && shows_a_choice(trust));
        let prompt = "╭───╮\n│ > Try \"fix the tests\" │\n╰───╯\n  ? for shortcuts";
        assert!(!shows_a_choice(prompt));
        assert!(!shows_a_choice("❯ \n"));
    }
}
