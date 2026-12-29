//! The workers: agents that Alibi runs itself, for a session that asked for them. The user can
//! talk to each one directly, and whoever started it hears about it when it asks.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use alibi_agents::{
    Ask, Asked, McpServer, Place, Provider, Role, SAME_WORK, Translation, Translator, Turn, Worker,
    local_model, place,
};
use alibi_core::{Task, *};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;
use serde_json::json;

use crate::app::{Alibi, View};
use crate::live::{MOST_RETURNS, folder_name};
use crate::menu::Undo;
use crate::overlay::Draft;
use crate::ui::state_word;

const MOST_OPEN: usize = 20;
/// The last check may still be on its way to becoming evidence.
const SETTLES: Millis = 1500;
/// Less than what Claude Code waits for a tool.
const LONGEST_WAIT: Millis = 50_000;
/// What a worker reads after its task. Small models do better with it than with tools alone.
const ENDING: &str = "Keep your steps up to date with the write_plan tool. When you finish: if a web page changed, start its server and call the \
    show_work tool with the steps that show it works. Then call finish_report with a few short \
    points: what works, what is missing.";
/// What an agent without a terminal reads when it leads.
const LEADING: &str = "You lead this work. First write down your steps with write_plan, and \
    call it again each time you go on to the next one. You may do the work yourself, or hand pieces that do not depend on each \
    other to workers with spawn_worker, then read each outcome with worker_result and check it.";

fn role(parent: Option<Id>) -> Role {
    match parent {
        Some(_) => Role::Worker,
        None => Role::Lead,
    }
}

struct Member {
    /// Itself, when the user started it.
    lead: Id,
    /// The tools it uses to show its work and, if it leads, to use workers.
    tools: Option<McpServer>,
    provider: Option<Provider>,
    /// Which program has its model, while that is being asked. It waits for the answer.
    finding: Option<mpsc::Receiver<Result<Provider, String>>>,
    model: Option<String>,
    effort: String,
    place: Place,
    translator: Translator,
    running: Option<Worker>,
    /// What it has been told and has not read yet.
    told: VecDeque<String>,
    in_line_since: Millis,
    ended: Option<Millis>,
    returns: u8,
    /// What it did against a block in its last turn.
    broke: Option<String>,
    /// The commit where the work it was sent back for began, so undoing it is not doing it again.
    since: Option<String>,
    said: String,
}

impl Member {
    fn is_busy(&self) -> bool {
        self.running.is_some() || self.ended.is_some() || !self.told.is_empty()
    }

    /// Its turn is still going, or it has one to take. A finished turn has nothing to stop.
    fn can_stop(&self) -> bool {
        self.ended.is_none() && self.is_busy()
    }
}

/// A worker whose folder and model were looked for away from the window's thread.
struct Order {
    by: By,
    name: String,
    task: String,
    effort: String,
    ready: Result<(Place, Option<(Provider, String)>), String>,
}

pub enum By {
    Agent(Id, Asked),
    /// With the sheet it was asked in.
    User(Id),
    /// Somebody who came in through the door, with the id it was told.
    Visitor(Id),
}

struct Waiting {
    worker: Id,
    until: Millis,
    asked: Asked,
}

pub struct Crew {
    members: HashMap<Id, Member>,
    orders: (mpsc::Sender<Order>, mpsc::Receiver<Order>),
    waiting: Vec<Waiting>,
}

impl Default for Crew {
    fn default() -> Self {
        Self {
            members: HashMap::new(),
            orders: mpsc::channel(),
            waiting: Vec::new(),
        }
    }
}

impl Crew {
    pub fn is_busy(&self, worker: Id) -> bool {
        self.members.get(&worker).is_some_and(Member::is_busy)
    }

    /// Whether anybody works or waits its turn.
    pub fn works(&self) -> bool {
        self.members.values().any(Member::is_busy)
    }

    /// Whether somebody uses the account of Codex.
    pub fn uses_account(&self) -> bool {
        let mut all = self.members.values();
        all.any(|m| m.running.is_some() && m.provider.is_none())
    }

    pub fn can_stop(&self, worker: Id) -> bool {
        self.members.get(&worker).is_some_and(Member::can_stop)
    }

    /// Whether the user started it and it is still at hand.
    pub fn leads(&self, agent: Id) -> bool {
        self.members.get(&agent).is_some_and(|m| m.lead == agent)
    }

    pub fn is_in_line(&self, worker: Id) -> bool {
        self.members
            .get(&worker)
            .is_some_and(|m| m.running.is_none() && !m.told.is_empty())
    }

    /// Whether it is at hand, working or not.
    pub fn knows(&self, worker: Id) -> bool {
        self.members.contains_key(&worker)
    }

    /// Its last report, in its own words.
    pub fn said(&self, worker: Id) -> Option<&str> {
        let said = self.members.get(&worker)?.said.as_str();
        (!said.is_empty()).then_some(said)
    }

    pub fn branch(&self, worker: Id) -> Option<&str> {
        self.members.get(&worker)?.place.branch.as_deref()
    }

    pub fn processes(&self) -> impl Iterator<Item = (Id, Vec<u32>)> {
        self.members
            .iter()
            .filter_map(|(id, m)| Some((*id, m.running.as_ref()?.process_ids())))
    }
}

impl Alibi {
    pub fn is_worker(&self, id: Id) -> bool {
        self.world
            .agents
            .get(&id)
            .is_some_and(|a| a.kind != "claude")
    }

    /// Starts Codex, or a model on this computer, as the one who leads.
    /// The branch an agent has for itself, and nobody else writes on.
    pub fn own_branch(&self, agent: &Agent) -> Option<String> {
        if let Some(branch) = self.crew.branch(agent.id) {
            return Some(branch.into());
        }
        let copies = self.data.join("worktrees");
        let copy = Path::new(&agent.cwd).strip_prefix(copies).ok()?;
        let slug = copy.components().next()?;
        Some(format!("alibi/{}", slug.as_os_str().to_string_lossy()))
    }

    /// The project folder that a copy of ours was made from. Any other folder is its own.
    pub fn origin(&self, folder: &Path) -> PathBuf {
        let copies = self.data.join("worktrees");
        let from = || {
            let inside = folder.strip_prefix(&copies).ok()?;
            let slug = inside.components().next()?;
            // Alibi writes down where it came from. Git only knows its main folder.
            let mut note = slug.as_os_str().to_os_string();
            note.push(".from");
            if let Ok(root) = std::fs::read_to_string(copies.join(note)) {
                let part = inside.strip_prefix(slug).ok()?;
                return Some(
                    PathBuf::from(root)
                        .join(part)
                        .components()
                        .collect::<PathBuf>(),
                );
            }
            let copy = copies.join(slug);
            // `gitdir: C:/project/.git/worktrees/name`
            let link = std::fs::read_to_string(copy.join(".git")).ok()?;
            let link = PathBuf::from(link.strip_prefix("gitdir:")?.trim());
            let project = link.ancestors().nth(3)?;
            let part = inside.strip_prefix(slug).ok()?;
            Some(project.join(part).components().collect::<PathBuf>())
        };
        match from() {
            // A copy can be made from another copy.
            Some(from) if from != folder && from.starts_with(&copies) => self.origin(&from),
            Some(from) => from,
            None => folder.into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_lead(
        &mut self,
        sheet: Id,
        folder: PathBuf,
        name: String,
        task: String,
        local: bool,
        effort: String,
        own_copy: bool,
    ) {
        let how = (None, effort, own_copy);
        self.start_lead_as(By::User(sheet), folder, name, task, local, how);
    }

    /// For a visitor it starts without changing what the user looks at.
    pub fn start_lead_as(
        &mut self,
        by: By,
        folder: PathBuf,
        name: String,
        task: String,
        local: bool,
        (model, effort, own_copy): (Option<String>, String, bool),
    ) {
        let out = self.crew.orders.0.clone();
        let worktrees = own_copy.then(|| self.data.join("worktrees"));
        let instructions = self.said_to_all();
        std::thread::spawn(move || {
            let find = || {
                // Without a model there is nothing to make a copy for.
                let brain = local.then(|| local_model(model.as_deref())).transpose()?;
                let place = match &worktrees {
                    Some(worktrees) => own_place(&folder, worktrees, &name)?,
                    None => Place {
                        folder: folder.clone(),
                        branch: None,
                    },
                };
                Ok((place, brain))
            };
            let ready = find();
            let _ = out.send(Order {
                by,
                name,
                task: with_instructions(format!("{task}\n\n{LEADING}"), &instructions),
                effort,
                ready,
            });
        });
    }

    pub fn crew_asked(&mut self, lead: Id, asked: Asked) {
        let own = |worker: &Id| {
            self.crew
                .members
                .get(worker)
                .filter(|m| m.lead == lead && *worker != lead)
                .ok_or_else(|| format!("You started no worker with the id {worker}"))
        };
        match &asked.ask {
            Ask::Spawn {
                name,
                task,
                local,
                model,
                share_folder,
            } => {
                let open = self.crew.members.values().filter(|m| m.is_busy()).count();
                if open >= MOST_OPEN {
                    return asked.answer(Err(format!(
                        "There are {open} workers already. Wait for one with worker_result"
                    )));
                }
                let Some(folder) = self.world.agents.get(&lead).map(|a| a.cwd.clone()) else {
                    return asked.answer(Err("Alibi does not know this session".into()));
                };
                let task = with_instructions(task.clone(), &self.said_to_all());
                let name = name.trim().to_string();
                let (local, model) = (*local, model.clone());
                let worktrees = (!share_folder).then(|| self.data.join("worktrees"));
                let out = self.crew.orders.0.clone();
                std::thread::spawn(move || {
                    let folder = PathBuf::from(folder);
                    let find = || {
                        let brain = local.then(|| local_model(model.as_deref())).transpose()?;
                        let place = match &worktrees {
                            Some(worktrees) => place(&folder, worktrees, &name)?,
                            None => Place {
                                folder: folder.clone(),
                                branch: None,
                            },
                        };
                        Ok((place, brain))
                    };
                    let ready = find();
                    let by = By::Agent(lead, asked);
                    let _ = out.send(Order {
                        by,
                        name,
                        task,
                        effort: String::new(),
                        ready,
                    });
                });
            }
            // Whoever leads shows its own work through `film`.
            Ask::Show { .. } => {}
            Ask::Week => self.answer_week(lead, asked),
            Ask::Block(block) => {
                let block = block.clone();
                self.propose_block(block, asked);
            }
            Ask::Status => {
                let mut mine: Vec<Id> = self
                    .crew
                    .members
                    .iter()
                    .filter(|(id, m)| m.lead == lead && **id != lead)
                    .map(|(id, _)| *id)
                    .collect();
                mine.sort_unstable();
                let lines: Vec<String> = mine.into_iter().map(|id| self.doing(id)).collect();
                asked.answer(Ok(if lines.is_empty() {
                    "You have started no workers.".into()
                } else {
                    lines.join("\n")
                }));
            }
            Ask::Result(worker) => match own(worker) {
                Ok(_) => {
                    let worker = *worker;
                    self.crew.waiting.push(Waiting {
                        worker,
                        until: now() + LONGEST_WAIT,
                        asked,
                    });
                }
                Err(e) => asked.answer(Err(e)),
            },
            Ask::Message(worker, text) => {
                let told = own(worker).map(|_| (*worker, text.clone()));
                let told = told.and_then(|(worker, text)| self.tell_worker(worker, text));
                asked.answer(told.map(|()| "It reads it when its current turn ends.".into()));
            }
        }
    }

    /// Takes in what the workers did, starts the next in line and answers who waits.
    pub fn crew_moves(&mut self) -> Vec<(String, Translation)> {
        let mut heard = Vec::new();
        while let Ok(order) = self.crew.orders.1.try_recv() {
            heard.extend(self.hire(order));
        }
        let at = now();
        let mut asked = Vec::new();
        let mut problem = None;
        for (id, m) in &mut self.crew.members {
            if let Some(found) = m.finding.as_ref().and_then(|f| f.try_recv().ok()) {
                m.finding = None;
                match found {
                    Ok(provider) => m.provider = Some(provider),
                    Err(e) => {
                        // It is looked for again the next time someone writes to it.
                        problem = Some((*id, e, std::mem::take(&mut m.told)));
                    }
                }
            }
            let folder = m.place.folder.display().to_string();
            if let Some(tools) = &m.tools {
                asked.extend(
                    tools
                        .asked()
                        .try_iter()
                        .map(|a| (*id, m.translator.task(), a)),
                );
                for declared in tools.calls().try_iter() {
                    let changes = m.translator.declared(declared);
                    let news = Translation {
                        changes,
                        ..Default::default()
                    };
                    heard.push((folder.clone(), news));
                }
            }
            while let Some(worker) = &m.running {
                let payload = match worker.events().try_recv() {
                    Ok(payload) => payload,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        m.running = None;
                        m.ended = Some(at);
                        break;
                    }
                };
                if payload["hook_event_name"] == "AlibiBroke" {
                    m.broke = payload["reason"].as_str().map(str::to_string);
                    m.since = payload["since"].as_str().map(str::to_string);
                    let names = payload["blocks"].as_array().into_iter().flatten();
                    let names =
                        names.filter_map(|n| serde_json::from_value::<Block>(n.clone()).ok());
                    let changes =
                        names.map(|b| crate::lessons::stopped(*id, &crate::lessons::named(&b)));
                    let news = Translation {
                        changes: changes.collect(),
                        ..Default::default()
                    };
                    heard.push((folder.clone(), news));
                    continue;
                }
                let failed = payload["hook_event_name"] == "StopFailure";
                if let Some(said) = payload["last_assistant_message"].as_str() {
                    m.said = said.trim().into();
                }
                let mut news = m.translator.translate(&payload);
                if failed {
                    news.changes.push(Change::AgentState {
                        agent_id: *id,
                        state: AgentState::Failed,
                        at,
                    });
                }
                heard.push((folder.clone(), news));
            }
        }
        if let Some((id, why, told)) = problem {
            self.crew.members.remove(&id);
            self.problem = Some(why);
            self.not_told(id, told);
        }
        for (id, task, asked) in asked {
            match asked.ask {
                Ask::Show { .. } => self.film(id, task, asked),
                _ => self.crew_asked(id, asked),
            }
        }
        self.settle(at);
        heard.extend(self.start_next());
        self.answer_waiting(at);
        heard
    }

    fn hire(&mut self, order: Order) -> Option<(String, Translation)> {
        let Order {
            by,
            name,
            task,
            effort,
            ready,
        } = order;
        let (place, brain) = match (ready, by) {
            (Ok((place, brain)), by) => (place, (brain, by)),
            (Err(e), By::Agent(_, asked)) => {
                asked.answer(Err(e));
                return None;
            }
            (Err(e), by) => {
                if let By::Visitor(id) = by {
                    self.others.coming.remove(&id);
                }
                self.problem = Some(e);
                if let By::User(sheet) = by {
                    self.arrived(sheet, false);
                }
                return None;
            }
        };
        let (brain, by) = brain;
        // Whoever asked for it may have stopped it before it began.
        if matches!(by, By::Visitor(id) if !self.others.coming.remove(&id)) {
            return None;
        }
        let folder = place.folder.display().to_string();
        let mut changes = Vec::new();
        let (parent_id, project_id, wanted) = match &by {
            By::Agent(lead, asked) => {
                let wanted = match &asked.ask {
                    Ask::Spawn { model, .. } => model.clone(),
                    _ => None,
                };
                (Some(*lead), self.world.agents.get(lead)?.project_id, wanted)
            }
            By::User(_) | By::Visitor(_) => {
                let project = self.project_at(&place.folder);
                let id = project.id;
                changes.push(Change::Project(project));
                (None, id, None)
            }
        };
        let model = brain.as_ref().map(|(_, model)| model.clone()).or(wanted);
        let name = match (name.is_empty(), parent_id) {
            (false, _) => name,
            (true, Some(_)) => "Worker".into(),
            (true, None) => folder_name(&self.origin(&place.folder)),
        };
        let agent = Agent {
            id: match &by {
                By::Visitor(id) => *id,
                _ => new_id(),
            },
            project_id,
            parent_id,
            name,
            kind: "codex".into(),
            model: model.clone().unwrap_or_default(),
            is_local: brain.is_some(),
            cwd: folder.clone(),
            state: AgentState::Starting,
            external_id: None,
            started_at: now(),
            ended_at: None,
        };
        if let By::Agent(_, asked) = by {
            let branch = match &place.branch {
                Some(branch) => format!("on the branch {branch}"),
                None => "in a shared folder".into(),
            };
            asked.answer(Ok(format!(
                "Worker {} has the task, {branch}, in {folder}. Read its outcome with worker_result.",
                agent.id
            )));
        } else if let By::User(sheet) = by {
            self.arrived(sheet, true);
            // The user has just asked for it, so this is what they want to see.
            if !self.is_composing() {
                self.work = Some(agent.id);
                self.view = View::Work;
            }
        }
        let tools = McpServer::start(role(parent_id)).ok();
        let ending = tools.as_ref().filter(|_| self.settings.ask_report);
        let task = match ending {
            Some(_) => format!("{task}\n\n{ENDING}"),
            None => task,
        };
        self.crew.members.insert(
            agent.id,
            Member {
                lead: parent_id.unwrap_or(agent.id),
                tools,
                provider: brain.map(|(provider, _)| provider),
                finding: None,
                model,
                effort,
                place,
                translator: Translator::new(agent.clone()),
                running: None,
                told: [task].into(),
                in_line_since: now(),
                ended: None,
                returns: 0,
                broke: None,
                since: None,
                said: String::new(),
            },
        );
        changes.push(Change::Agent(agent));
        let news = Translation {
            changes,
            ..Default::default()
        };
        Some((folder, news))
    }

    /// What it was told did not arrive: the words go back to the letter for it, and work that was
    /// sent back with them waits for the user again.
    fn not_told(&mut self, id: Id, told: VecDeque<String>) {
        let mine = told
            .iter()
            .map(|text| text.strip_prefix(SAME_WORK).unwrap_or(text));
        let text = mine.collect::<Vec<_>>().join("\n\n");
        if text.trim().is_empty() {
            return;
        }
        self.drafts.insert(Draft::Letter(id), text);
        self.moved = true;
        let last = self.task_of(id).cloned();
        if let Some(mut task) =
            last.filter(|t| t.sent_back_at().is_some_and(|at| now() - at < 300_000))
        {
            task.reviewed_at = None;
            task.outcome = None;
            self.record(vec![Change::Task(task)]);
        }
    }

    /// The task a worker is on, or was.
    fn task_of(&self, worker: Id) -> Option<&Task> {
        let tasks = self.world.tasks.values();
        tasks.filter(|t| t.agent_id == worker).max_by_key(|t| t.id)
    }

    /// Work that ended without proof goes back, if the user asked for that.
    fn settle(&mut self, at: Millis) {
        let ready: Vec<Id> = self
            .crew
            .members
            .iter()
            .filter(|(_, m)| m.ended.is_some_and(|e| at - e >= SETTLES))
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            let done = self
                .world
                .agents
                .get(&id)
                .is_some_and(|a| a.state == AgentState::Done);
            let lacking = self.task_of(id).filter(|_| done).and_then(|t| self.owes(t));
            let Some(m) = self.crew.members.get_mut(&id) else {
                continue;
            };
            m.ended = None;
            let broke = m.broke.take().filter(|_| done);
            if let Some((why, most)) = broke.map(|why| (why, MOST_RETURNS)).or(lacking)
                && m.told.is_empty()
                && m.returns < most
            {
                m.returns += 1;
                m.told.push_back(format!("{SAME_WORK}{why}"));
                m.in_line_since = at;
            }
        }
    }

    fn start_next(&mut self) -> Vec<(String, Translation)> {
        let mut heard = Vec::new();
        let mut line: Vec<(Millis, Id)> = self
            .crew
            .members
            .iter()
            .filter(|(_, m)| m.running.is_none() && m.ended.is_none() && !m.told.is_empty())
            .filter(|(_, m)| m.finding.is_none())
            .map(|(id, m)| (m.in_line_since, *id))
            .collect();
        line.sort_unstable();
        for (_, id) in line {
            let local = self.crew.members[&id].provider.is_some();
            // Whoever leads waits for the others, so it never takes one of their places.
            let leads = self.crew.leads(id);
            let busy = self
                .crew
                .members
                .iter()
                .filter(|(id, m)| m.lead != **id && m.running.is_some())
                .filter(|(_, m)| m.provider.is_some() == local)
                .count();
            let most = if local {
                self.settings.local_workers
            } else {
                self.settings.other_workers
            };
            if !leads && busy >= most.max(1) as usize {
                continue;
            }
            let thread = self
                .world
                .agents
                .get(&id)
                .and_then(|a| a.external_id.clone());
            let watch = self.recorder.as_ref().map(|r| r.watch());
            let Some(m) = self.crew.members.get_mut(&id) else {
                continue;
            };
            let folder = m.place.folder.display().to_string();
            let root = folder.clone();
            let prompt = m.told.drain(..).collect::<Vec<_>>().join("\n\n");
            let turn = Turn {
                prompt: prompt.clone(),
                thread,
                model: m.model.clone(),
                provider: m.provider,
                effort: m.effort.clone(),
                blocks: self.settings.blocks.clone(),
                since: m.since.take(),
                folder: m.place.folder.clone(),
                tools: m.tools.as_ref().map(|t| t.url().to_string()),
                on_start: Box::new(move |call, command| {
                    if let Some(watch) = &watch {
                        watch.before(call, &root, command);
                    }
                }),
            };
            match Worker::start(turn) {
                Ok(worker) => m.running = Some(worker),
                Err(e) => {
                    let mut news = m.translator.translate(
                        &json!({ "hook_event_name": "UserPromptSubmit", "prompt": prompt }),
                    );
                    let stopped = m
                        .translator
                        .translate(&json!({ "hook_event_name": "StopFailure", "error": e }));
                    news.changes.extend(stopped.changes);
                    news.changes.push(Change::AgentState {
                        agent_id: id,
                        state: AgentState::Failed,
                        at: now(),
                    });
                    m.said = e;
                    heard.push((folder, news));
                }
            }
        }
        heard
    }

    fn answer_waiting(&mut self, at: Millis) {
        for wait in std::mem::take(&mut self.crew.waiting) {
            if !self.crew.is_busy(wait.worker) {
                wait.asked.answer(Ok(self.report(wait.worker)));
            } else if at >= wait.until {
                let doing = self.doing(wait.worker);
                wait.asked.answer(Ok(format!("Still busy. {doing}")));
            } else {
                self.crew.waiting.push(wait);
            }
        }
    }

    /// One line about a worker, for the agent that started it.
    fn doing(&self, id: Id) -> String {
        let Some(a) = self.world.agents.get(&id) else {
            return String::new();
        };
        let state = if self.crew.is_in_line(id) {
            "Waiting for its turn"
        } else {
            state_word(a.state)
        };
        let last = self
            .world
            .events(id)
            .last()
            .map(|e| format!(". Last step: {}", e.summary))
            .unwrap_or_default();
        format!("{id} \"{}\": {state}{last}", a.name)
    }

    /// The outcome of a worker: what it says and, apart from it, what Alibi saw.
    fn report(&self, id: Id) -> String {
        let mut parts = vec![self.doing(id)];
        if let Some(said) = self.crew.said(id) {
            parts.push(format!("Its report:\n{said}"));
        }
        let Some(task) = self.task_of(id) else {
            return parts.join("\n\n");
        };
        parts.push(self.what_alibi_saw(task));
        let files = self.files_changed(task);
        if !files.is_empty() {
            let place = &self.crew.members[&id].place;
            let folder = place.folder.display();
            let place = match &place.branch {
                Some(branch) => {
                    format!("in the git worktree {folder} (branch {branch}), not committed")
                }
                None => format!("in {folder}"),
            };
            parts.push(format!("Files it changed, {place}:\n{}", files.join("\n")));
        }
        parts.join("\n\n")
    }

    /// Each claim of a task and what became of it.
    pub fn what_alibi_saw(&self, task: &Task) -> String {
        let claims: Vec<String> = self
            .world
            .claims(task.id)
            .iter()
            .filter(|claim| !self.world.is_look(claim.id))
            .map(|claim| {
                let how = match self.world.claim_verdict(task, claim.id) {
                    Verdict::Proven => "proven",
                    Verdict::Failed => "the check failed",
                    Verdict::Outdated => "checked, but files changed after it",
                    Verdict::Unproven => "nothing shows it",
                };
                let evidence = self.world.evidence(claim.id);
                let newest = evidence.iter().max_by_key(|e| (e.created_at, e.id));
                let by = newest
                    .map(|e| format!(" ({})", e.summary))
                    .unwrap_or_default();
                format!("- {}: {how}{by}", claim.text)
            })
            .collect();
        if claims.is_empty() {
            "Alibi saw no check, so nothing it says is proven.".into()
        } else {
            format!("What Alibi saw:\n{}", claims.join("\n"))
        }
    }

    pub fn files_changed(&self, task: &Task) -> Vec<String> {
        let mut files: Vec<String> = self
            .world
            .task_events(task)
            .iter()
            .filter(|e| e.kind == EventKind::Edit)
            .filter_map(|e| Some(self.short_path(e.path.as_deref()?)))
            .collect();
        files.sort_unstable();
        files.dedup();
        files
    }

    /// Queues something for a worker to read, also one from an earlier day.
    pub fn tell_worker(&mut self, id: Id, text: String) -> Result<(), String> {
        if !self.crew.members.contains_key(&id) {
            let member = self.recall(id)?;
            self.crew.members.insert(id, member);
        }
        let Some(m) = self.crew.members.get_mut(&id) else {
            return Ok(());
        };
        if m.told.is_empty() {
            m.in_line_since = now();
        }
        m.returns = 0;
        m.told.push_back(text);
        Ok(())
    }

    /// What it reads next goes on with this work, also when it was finished on another day.
    pub fn worker_goes_on(&mut self, id: Id, task: Task) {
        if let Some(m) = self.crew.members.get_mut(&id) {
            m.translator.go_on(task);
        }
    }

    fn recall(&self, id: Id) -> Result<Member, String> {
        let agent = self.world.agents.get(&id).ok_or("That worker is gone")?;
        let folder = PathBuf::from(&agent.cwd);
        if !folder.is_dir() {
            return Err(format!("The folder {} is gone", agent.cwd));
        }
        let model = Some(agent.model.clone()).filter(|m| !m.is_empty());
        let finding = agent.is_local.then(|| {
            let (out, found) = mpsc::channel();
            let model = model.clone();
            std::thread::spawn(move || {
                let _ = out.send(local_model(model.as_deref()).map(|(provider, _)| provider));
            });
            found
        });
        Ok(Member {
            lead: agent.parent_id.unwrap_or(id),
            tools: McpServer::start(role(agent.parent_id)).ok(),
            provider: None,
            finding,
            effort: String::new(),
            model,
            place: Place {
                folder,
                branch: None,
            },
            translator: Translator::new(agent.clone()),
            running: None,
            told: VecDeque::new(),
            in_line_since: now(),
            ended: None,
            returns: 0,
            broke: None,
            since: None,
            said: String::new(),
        })
    }

    /// Ends what a worker is doing. It can be told to go on later.
    pub fn stop_worker(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(m) = self.crew.members.get_mut(&id).filter(|m| m.can_stop()) else {
            if self.is_demo() {
                self.did(Undo::Said(
                    "This is the demo, so there is nobody to stop.".into(),
                ));
                cx.notify();
            }
            return;
        };
        m.told.clear();
        m.running = None;
        m.ended = None;
        m.said = "The user stopped it.".into();
        let stop = json!({ "hook_event_name": "StopFailure", "error": "you stopped it" });
        let mut changes = m.translator.translate(&stop).changes;
        changes.push(Change::AgentState {
            agent_id: id,
            state: AgentState::Closed,
            at: now(),
        });
        self.record(changes);
        let name = self.world.agents.get(&id).map_or("It", |a| &a.name);
        self.did(Undo::Said(format!(
            "{name} was stopped. Write to it to go on."
        )));
        cx.notify();
    }

    // ---- writing to a worker

    pub fn write_to(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        self.put_aside(cx);
        let letter = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("What should it do next?")
                .default_value(self.drafts.remove(&Draft::Letter(id)).unwrap_or_default())
        });
        letter.update(cx, |n, cx| n.focus(window, cx));
        cx.subscribe_in(&letter, window, |this, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            ) {
                this.send_letter(window, cx);
            }
        })
        .detach();
        self.letter = Some((id, letter));
        cx.notify();
    }

    pub fn send_letter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, letter)) = self.letter.clone() else {
            return;
        };
        let text = letter.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.letter = None;
        let busy = self.crew.is_busy(id);
        if self.is_demo() {
            self.did(Undo::Said("This is the demo, so nobody reads it.".into()));
        } else if let Err(e) = self.tell_worker(id, text.clone()) {
            self.problem = Some(e);
            self.drafts.insert(Draft::Letter(id), text);
        } else {
            let when = if busy {
                "It reads it when its current turn ends."
            } else {
                "It starts now."
            };
            self.did(Undo::Said(format!("Sent. {when}")));
        }
        self.keep_words(cx);
        self.take_keys(window, cx);
        cx.notify();
    }
}
/// The task goes first, because the work is called like its first line.
fn with_instructions(task: String, instructions: &str) -> String {
    match instructions.trim() {
        "" => task,
        said => format!("{task}\n\nWhat the user asks of every agent:\n{said}"),
    }
}

/// A copy of the project for one session. The user asked for it, so when it cannot be, they hear why.
pub fn own_place(project: &Path, worktrees: &Path, name: &str) -> Result<Place, String> {
    let name = if name.trim().is_empty() {
        "session"
    } else {
        name
    };
    let place = place(project, worktrees, name)?;
    match place.branch {
        Some(_) => Ok(place),
        None => Err(format!(
            "Git has nothing of {} yet, so there is nothing to copy. Start the session without its own copy.",
            project.display()
        )),
    }
}
