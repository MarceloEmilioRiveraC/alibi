//! Real sessions: starting them, following what they report and talking back to them.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alibi_agents::programs::{self, Program, Told, Wish};
use alibi_agents::{
    Ask, Asked, Declared, McpServer, Receiver, Role, SAME_WORK, Session, Size as Cells,
    Translation, Translator, servers, waits_for_subagents,
};
use alibi_core::{Task, *};
use alibi_recorder::{Answer, Ran, Show, ShowStep, Watch, home, usual_claim};
use gpui_kit::*;

use crate::agents::Filter;
use crate::app::{Alibi, View};
use crate::back::{Keeping, only_reads};
use crate::menu::Undo;
use crate::overlay::Draft;
use crate::terminal::Terminal;

pub struct Live {
    pub program: &'static dyn Program,
    pub session: Rc<Session>,
    pub terminal: Entity<Terminal>,
    pub root: String,
    pub receiver: Receiver,
    /// Lets the agent say what it claims. Missing if it could not start: nothing else needs it.
    claims: Option<McpServer>,
    pub translator: Translator,
    closed: bool,
    /// It said it is running, so whatever it asked before starting is answered.
    pub ready: bool,
    box_since: Option<Instant>,
    /// It asked something, and whether that took the place of its box already.
    asking: Option<bool>,
    /// It asks something before starting, and that was written down.
    held: bool,
    /// A hook of it was heard, or the user knows that none comes.
    spoke: bool,
    /// Since when it works and says nothing.
    deaf_since: Option<Instant>,
    /// Claims the agent repeated, by the id it was given, and the one that stands for them.
    same: HashMap<Id, Id>,
}

/// What stands between each agent and finishing, by its own program's id. The hook thread
/// reads it, so it is a copy.
#[derive(Default)]
pub struct Missing {
    /// The task, what to say and how many times at most.
    pub lacking: HashMap<String, (Id, String, u8)>,
    returned: HashMap<Id, u8>,
    pub blocks: Vec<Block>,
    /// Who was stopped by one, by the id of its own program and the one of its lead, and by which.
    pub stopped: Vec<(String, String, String)>,
}

/// After this many returns the work goes to the user as it is.
pub const MOST_RETURNS: u8 = 2;

/// Files that people see as a page.
const SCREENS: [&str; 16] = [
    "html", "htm", "css", "scss", "sass", "less", "jsx", "tsx", "vue", "svelte", "astro", "hbs",
    "ejs", "erb", "cshtml", "razor",
];

fn gate(
    missing: &Arc<Mutex<Missing>>,
    watch: Option<Watch>,
    root: &str,
    keep_days: u32,
) -> alibi_agents::Gate {
    let (missing, root) = (missing.clone(), root.to_string());
    let keeping: Mutex<Option<Arc<Keeping>>> = Mutex::default();
    Arc::new(move |hook| {
        let said = |key: &str| hook[key].as_str().unwrap_or_default();
        if said("hook_event_name") == "UserPromptSubmit" {
            let oldest = now() - Millis::from(keep_days) * 86_400_000;
            let copy = Keeping::start(&root, said("session_id"), oldest);
            *keeping.lock().ok()? = Some(Arc::new(copy));
            return None;
        }
        if said("hook_event_name") == "PreToolUse" {
            {
                // Someone else's panic does not switch the blocks off. A slow disk does not hold
                // the window, so they are taken along.
                let look = || missing.lock().unwrap_or_else(|e| e.into_inner());
                let blocks = look().blocks.clone();
                let (tool, input) = (said("tool_name"), &hook["tool_input"]);
                let stopped = stopped_by(&blocks, &root, tool, input, |file| {
                    let was = std::fs::read(Path::new(&root).join(file)).ok()?;
                    Some(String::from_utf8_lossy(&was).into_owned())
                });
                if let Some((says, name)) = stopped.map(|b| (b.says(), crate::lessons::named(b))) {
                    let who = (said("agent_id").into(), said("session_id").into(), name);
                    look().stopped.push(who);
                    return Some(says);
                }
            }
            if !only_reads(said("tool_name")) {
                let copy = keeping.lock().ok()?.clone();
                copy.inspect(|copy| copy.wait());
            }
            let command = hook["tool_input"]["command"].as_str().unwrap_or_default();
            // Only a subagent can have a folder of its own.
            let place = match said("agent_id") {
                "" => root.clone(),
                _ => home(&root, said("cwd")),
            };
            // The subagents of Claude Code share the tools of their lead, and what they say
            // would pass for its own.
            let tool = said("tool_name");
            let elsewhere = tool == "mcp__alibi__show_work" && place != root;
            if !said("agent_id").is_empty() && (tool == "mcp__alibi__finish_report" || elsewhere) {
                return Some(
                    "Only the lead reports to the user. End with your own answer: what works \
                     now, what is missing, and the steps that show it on the page."
                        .into(),
                );
            }
            if let Some(watch) = &watch {
                watch.before(said("tool_use_id"), &place, command);
            }
            return None;
        }
        // The main agent only pauses while its subagents work. A subagent lists itself.
        let pauses = said("hook_event_name") == "Stop" && waits_for_subagents(hook);
        if pauses || missing.lock().ok()?.lacking.is_empty() {
            return None;
        }
        // The last check may still be on its way to becoming evidence.
        std::thread::sleep(Duration::from_millis(1500));
        let mut missing = missing.lock().ok()?;
        let who = hook["agent_id"].as_str().or(hook["session_id"].as_str())?;
        let (task, reason, most) = missing.lacking.get(who).cloned()?;
        let times = missing.returned.entry(task).or_default();
        *times += 1;
        (*times <= most).then_some(reason)
    })
}

/// Decides when to press Enter, by what is in the box each `PAUSE`.
struct Enter {
    only: Option<String>,
    before: Option<String>,
    still: u8,
    pressed: Option<String>,
    times: u8,
}

#[derive(Debug, PartialEq)]
enum Next {
    Wait,
    Press,
    Sent,
    /// Somebody else is writing there.
    Leave,
}

impl Enter {
    const PAUSE: Duration = Duration::from_millis(100);
    /// How many times it has to look the same: the program is done with the paste.
    const STILL: u8 = 3;

    fn new(only: Option<String>) -> Self {
        Self {
            only: only.map(|text| text.trim().to_string()),
            before: None,
            still: 0,
            pressed: None,
            times: 0,
        }
    }

    fn next(&mut self, inside: Option<String>) -> Next {
        let inside = inside.map(|text| text.trim().to_string());
        let Some(inside) = inside.filter(|text| !text.is_empty()) else {
            // Before Enter it is not there yet, and after it the program took it.
            return if self.times > 0 {
                Next::Sent
            } else {
                Next::Wait
            };
        };
        if self.pressed.as_ref().is_some_and(|sent| *sent != inside) {
            // It went, and the user is already writing the next one.
            return Next::Sent;
        }
        if self.before.as_ref() != Some(&inside) {
            self.before = Some(inside);
            self.still = 0;
            return Next::Wait;
        }
        self.still += 1;
        if self.still < Self::STILL {
            return Next::Wait;
        }
        if self.times == 3 || self.only.as_ref().is_some_and(|only| *only != inside) {
            return Next::Leave;
        }
        self.still = 0;
        self.times += 1;
        self.pressed = Some(inside);
        Next::Press
    }
}

pub struct Start {
    pub folder: std::path::PathBuf,
    /// The one that opens. A closed session goes on with its own.
    pub program: &'static dyn Program,
    pub name: String,
    pub model: Option<String>,
    pub prompt: Option<String>,
    /// Also on the phone of the user.
    pub phone: bool,
    /// With the Chrome of the user, where they are signed in.
    pub chrome: bool,
    /// Empty for what the program does by itself.
    pub effort: String,
    /// Continue this closed session instead of starting one.
    pub again: Option<Id>,
}

impl Live {
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// What is written in its box and not sent. `None` when it is not in sight.
    pub fn box_text(&self) -> Option<String> {
        self.program.box_text(&self.session.rows())
    }

    /// Whether its box is there for good, and was not only drawn before a question.
    fn shows_its_box(&mut self) -> bool {
        if self.box_text().is_none() {
            self.box_since = None;
            return false;
        }
        let since = *self.box_since.get_or_insert_with(Instant::now);
        since.elapsed() > Duration::from_secs(1)
    }

    /// Why nothing is known of it, once it has worked for a while without a word.
    fn is_deaf(&mut self) -> Option<&'static str> {
        const PATIENCE: Duration = Duration::from_secs(5);
        if self.spoke || self.closed {
            return None;
        }
        let why = self.program.is_deaf(&self.session.screen());
        if why.is_none() {
            self.deaf_since = None;
        }
        let why = why?;
        let since = *self.deaf_since.get_or_insert_with(Instant::now);
        (since.elapsed() > PATIENCE).then_some(why)
    }

    /// Whether the user answered in its terminal what it asked.
    fn was_answered(&mut self) -> bool {
        let Some(hidden) = self.asking else {
            return false;
        };
        let there = self.box_text().is_some();
        self.asking = if there && hidden {
            None
        } else {
            Some(hidden || !there)
        };
        there && hidden
    }
}

impl Alibi {
    /// Whether it started. If not, the problem says why.
    pub fn start_session(
        &mut self,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let started = self.try_start(&start, cx);
        let there = started.is_ok();
        match started {
            Ok(id) => {
                self.settings.used(&self.origin(&start.folder));
                self.settings.save(&self.data);
                self.filter = Filter::All;
                // Somebody who goes on with a closed session is looking at it.
                if start.again.is_none() && self.is_composing() {
                    let name = self
                        .world
                        .agents
                        .get(&id)
                        .map_or("The session", |a| &a.name);
                    let said = format!("\u{201c}{name}\u{201d} is open. It is in the list.");
                    self.did(crate::menu::Undo::Said(said));
                } else {
                    self.open_session_of(id, window, cx);
                }
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
        there
    }

    pub fn try_start(&mut self, start: &Start, cx: &mut Context<Self>) -> Result<Id, String> {
        let root = start.folder.display().to_string();
        if !start.folder.is_dir() {
            return Err(format!("{root} is not a folder"));
        }
        let old = start
            .again
            .and_then(|id| self.world.agents.get(&id))
            .cloned();
        let own = old.as_ref().and_then(|a| programs::of(&a.kind));
        let program = own.unwrap_or(start.program);
        let resume = old.as_ref().and_then(|a| a.external_id.clone());
        if old.is_some() && resume.is_none() {
            return Err(format!(
                "{} never said which session that was, so it cannot be opened again from here",
                program.name()
            ));
        }
        let watch = self.recorder.as_ref().map(|r| r.watch());
        let gate = gate(&self.missing, watch, &root, self.settings.keep_days);
        let receiver = Receiver::start(program, gate)?;
        let tools = McpServer::start(Role::Terminal).ok();
        let phone = match (&old, start.name.trim()) {
            _ if !start.phone || program.phone().is_none() => None,
            (Some(old), _) => Some(old.name.clone()),
            (None, "") => Some(folder_name(&start.folder)),
            (None, name) => Some(name.into()),
        };
        // What the user wrote for the program after `--` is for the one that usually opens.
        let usual = self.usual_program().id() == program.id();
        let plan = program.open(Wish {
            folder: start.folder.clone(),
            resume,
            model: start.model.clone(),
            effort: start.effort.clone(),
            prompt: start.prompt.clone(),
            phone,
            chrome: start.chrome && program.chrome().is_some(),
            instructions: self.settings.instructions.clone(),
            hooks: receiver.url(),
            tools: tools.as_ref().map(McpServer::url),
            private: self.data.join("sessions"),
            extra: self.extra.iter().filter(|_| usual).cloned().collect(),
        })?;
        plan.write_files()?;
        let size = Cells {
            cols: 110,
            rows: 34,
        };
        let session =
            Session::start_with(&plan.program, &plan.args, &plan.env, &start.folder, size)?;
        let session = Rc::new(session);

        let at = now();
        let project = self.project_at(&start.folder);
        // One that tells nothing is only a terminal, and nobody knows when it works.
        let mute = program.piece().is_some_and(|piece| !piece.is_there());
        let state = if mute {
            AgentState::Done
        } else {
            AgentState::Starting
        };
        let agent = match old {
            Some(a) => Agent {
                state,
                ended_at: None,
                ..a
            },
            None => Agent {
                id: new_id(),
                project_id: project.id,
                parent_id: None,
                name: if start.name.trim().is_empty() {
                    project.name.clone()
                } else {
                    start.name.trim().into()
                },
                kind: program.id().into(),
                model: start.model.clone().unwrap_or_default(),
                is_local: false,
                cwd: root.clone(),
                state,
                external_id: plan.session_id,
                started_at: at,
                ended_at: None,
            },
        };
        let id = agent.id;
        self.record(vec![Change::Project(project), Change::Agent(agent.clone())]);
        let text = self.settings.terminal_text;
        let terminal = cx.new(|cx| Terminal::new(session.clone(), size, text, cx));
        let live = Live {
            program,
            session,
            terminal,
            root: root.clone(),
            receiver,
            claims: tools,
            translator: Translator::new(agent),
            closed: false,
            ready: false,
            box_since: None,
            asking: None,
            held: false,
            spoke: false,
            deaf_since: None,
            same: HashMap::new(),
        };
        self.live.insert(id, live);
        if let Some(recorder) = &self.recorder {
            recorder.look(&root);
        }
        Ok(id)
    }

    /// Closes a session, with everything it started.
    pub fn end_session(&mut self, id: Id, cx: &mut Context<Self>) {
        if self.live.remove(&id).is_none() {
            return;
        }
        if self.terminal == Some(id) {
            self.terminal = None;
        }
        let children = self.world.children(Some(id)).filter(|c| c.state.is_live());
        let family = children.map(|c| c.id).filter(|c| !self.crew.is_busy(*c));
        let at = now();
        let close = |agent_id| Change::AgentState {
            agent_id,
            state: AgentState::Closed,
            at,
        };
        let changes = [id].into_iter().chain(family).map(close).collect();
        self.record(changes);
        self.tie_loose_ends();
        cx.notify();
    }

    pub fn project_at(&self, folder: &Path) -> Project {
        // A copy of a project is still that project.
        let folder = &self.origin(folder);
        let path = folder.display().to_string();
        let known = self.world.projects.values().find(|p| p.path == path);
        known.cloned().unwrap_or_else(|| Project {
            id: new_id(),
            path,
            name: folder_name(folder),
            created_at: now(),
        })
    }

    /// Shows the changes and keeps them.
    pub fn record(&mut self, changes: Vec<Change>) {
        self.apply(changes.clone());
        if let Some(recorder) = &self.recorder {
            recorder.record(changes);
        }
    }

    /// Takes in everything that arrived since the last look. Returns whether there was any.
    /// Whether something can arrive at any moment.
    pub fn is_busy(&self) -> bool {
        const WAIT: std::time::Duration = std::time::Duration::from_secs(10);
        let asked = |r: &alibi_recorder::Recorder| r.last_asked().elapsed() < WAIT;
        self.has_company()
            || self.is_demo()
            || !self.ready
            || self.others.is_on()
            || !self.rerunning.is_empty()
            || self.recorder.as_ref().is_some_and(asked)
    }

    /// The hooks read the blocks from here.
    pub fn share_blocks(&self) {
        let mut missing = self.missing.lock().unwrap_or_else(|e| e.into_inner());
        if missing.blocks != self.settings.blocks {
            missing.blocks.clone_from(&self.settings.blocks);
        }
    }

    pub fn listen(&mut self) -> bool {
        let mut heard = Vec::new();
        let mut asked = Vec::new();
        let mut ended = false;
        for (id, live) in &mut self.live {
            while let Ok(payload) = live.receiver.events().try_recv() {
                live.spoke = true;
                if payload["hook_event_name"] == "SessionStart" {
                    // Some say it and then ask who the user is. Those are ready with their box.
                    live.ready |= !live.program.answers_in_silence();
                    live.held &= live.ready;
                }
                let asks = payload["notification_type"] == "permission_prompt";
                if live.program.answers_in_silence() {
                    live.asking = asks.then_some(false);
                }
                let news = live.translator.translate(&payload);
                for held in &news.settled {
                    live.receiver.answer(*held, &serde_json::json!({}));
                }
                heard.push((live.root.clone(), news));
            }
            if live.was_answered() {
                heard.push((live.root.clone(), live.translator.answered()));
            }
            if !live.ready && !live.closed && live.shows_its_box() {
                // Some say that they started only when they are asked for something.
                live.ready = true;
                let start = serde_json::json!({ "hook_event_name": "SessionStart" });
                heard.push((live.root.clone(), live.translator.translate(&start)));
            }
            let mute = !live.ready && !live.held && !live.closed;
            if mute && crate::others::shows_a_choice(&live.session.screen()) {
                live.held = true;
                let question = "It asks something before it starts. Answer in its terminal";
                heard.push((live.root.clone(), live.translator.held(question)));
            }
            if let Some(why) = live.is_deaf() {
                live.spoke = true;
                heard.push((live.root.clone(), live.translator.held(why)));
            }
            if let Some(claims) = &live.claims {
                asked.extend(claims.asked().try_iter().map(|a| (*id, a)));
                while let Ok(mut declared) = claims.calls().try_recv() {
                    // The same claim said twice, or already made by Alibi, stays one.
                    match &mut declared {
                        Declared::Claim { claim_id, text } => {
                            *text = usual_claim(text).to_string();
                            let task = live.translator.task();
                            let known = task.and_then(|task| {
                                self.world.claims(task).iter().find(|c| c.text == *text)
                            });
                            if let Some(known) = known {
                                live.same.insert(*claim_id, known.id);
                                continue;
                            }
                        }
                        Declared::Evidence { claim_id, .. } => {
                            *claim_id = *live.same.get(claim_id).unwrap_or(claim_id);
                        }
                        Declared::Report(_) | Declared::Plan(..) => {}
                    }
                    let changes = live.translator.declared(declared);
                    heard.push((
                        live.root.clone(),
                        Translation {
                            changes,
                            ..Default::default()
                        },
                    ));
                }
            }
            if let Some(code) = live.session.exit_code().filter(|_| !live.closed) {
                live.closed = true;
                ended = true;
                // Its workers are Alibi's, so they finish what they are doing.
                let children = self.world.children(Some(*id)).map(|a| a.id);
                let family =
                    std::iter::once(*id).chain(children.filter(|c| !self.crew.is_busy(*c)));
                let at = now();
                let state = if code == 0 {
                    AgentState::Closed
                } else {
                    AgentState::Failed
                };
                let close = |agent_id| Change::AgentState {
                    agent_id,
                    state,
                    at,
                };
                let changes = family.map(close).collect();
                heard.push((
                    live.root.clone(),
                    Translation {
                        changes,
                        ..Default::default()
                    },
                ));
            }
        }
        for (lead, asked) in asked {
            match asked.ask {
                Ask::Show { .. } => {
                    let task = self.live.get(&lead).and_then(|l| l.translator.task());
                    self.film(lead, task, asked);
                }
                _ => self.crew_asked(lead, asked),
            }
        }
        heard.extend(self.crew_moves());
        let mut any = !heard.is_empty();
        any |= self.note_stopped();
        for (root, news) in heard {
            let ended: Vec<Task> = (news.changes.iter())
                .filter_map(|c| match c {
                    Change::Task(t) if t.finished_at.is_some() => Some(t.clone()),
                    _ => None,
                })
                .collect();
            self.record(news.changes);
            ended.iter().for_each(|t| self.look_at_page(t));
            let Some(recorder) = &self.recorder else {
                continue;
            };
            // A subagent may work in a git worktree of its own.
            let place = |agent: Id| {
                let own = self.world.agents.get(&agent).map(|a| a.cwd.clone());
                own.unwrap_or_else(|| root.clone())
            };
            for edit in news.edited {
                let place = place(edit.agent_id);
                recorder.edited(
                    edit.agent_id,
                    edit.event_id,
                    &place,
                    &edit.path,
                    edit.before,
                );
            }
            for run in news.observed {
                recorder.ran(Ran {
                    task_id: run.task_id,
                    root: place(run.agent_id),
                    cwd: run.cwd,
                    command: run.command,
                    output: run.output,
                    exit_code: run.exit_code,
                    call: run.call,
                });
            }
        }
        if ended {
            self.tie_loose_ends();
        }
        while let Some(Ok(answer)) = self.recorder.as_ref().map(|r| r.answers().try_recv()) {
            any = true;
            self.hear(answer);
        }
        while let Ok(found) = self.ports.1.try_recv() {
            any = true;
            self.servers_found(found);
        }
        if any {
            self.update_missing();
        }
        any
    }

    fn hear(&mut self, answer: Answer) {
        match answer {
            Answer::Loaded(changes) => {
                self.apply(changes);
                self.ready = true;
                self.loaded = true;
                self.tie_loose_ends();
                self.look_at_all();
            }
            Answer::Changes(changes) => {
                self.apply(changes);
                if self.task.is_none() {
                    self.task = self.world.review_queue().first().map(|(t, _)| t.id);
                }
            }
            Answer::Blob(key, bytes) => {
                self.keep_blob(key, bytes);
            }
            Answer::Diff(task, diff) => {
                let old = self.diffs.insert(task, diff.into());
                if old.is_none_or(|old| old.text != self.diffs[&task].text) {
                    self.seen.remove(&task);
                }
                // They were laid out from the one before.
                self.lines.remove(&format!("diff {task}"));
            }
            Answer::RerunDone(task) => {
                self.rerunning.remove(&task);
            }
            Answer::Wiped => {
                self.world = World::default();
                self.task = None;
                self.agent = None;
            }
            Answer::Problem(text) => {
                // Without a history Alibi still works, it only forgets.
                self.ready = true;
                self.problem = Some(text);
            }
        }
    }

    /// Looks for the servers the sessions opened, away from the window's thread.
    pub fn look_for_servers(&self) {
        if self.is_demo() {
            return;
        }
        let families: Vec<(Id, Vec<u32>)> = self
            .live
            .iter()
            .filter(|(_, l)| !l.closed)
            .map(|(id, l)| (*id, l.session.process_ids()))
            .chain(self.crew.processes())
            .collect();
        if families.is_empty() && self.world.servers.values().all(|s| s.stopped_at.is_some()) {
            return;
        }
        let out = self.ports.0.clone();
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for (agent, pids) in families {
                // Some programs listen for themselves, and that is no server of the project.
                let all = servers::scan(&pids).into_iter();
                for l in all.filter(|l| !programs::is_itself(&l.process_name)) {
                    let reply = servers::probe(l.port);
                    let command = l.command_line.as_deref().unwrap_or(&l.process_name);
                    found.push((agent, l.port, server_name(command, &l.process_name), reply));
                }
            }
            let _ = out.send(found);
        });
    }

    fn servers_found(&mut self, found: Vec<Found>) {
        let mut changes = Vec::new();
        for (agent, port, name, reply) in &found {
            let Some(project_id) = self.world.agents.get(agent).map(|a| a.project_id) else {
                continue;
            };
            changes.push(Change::Server(Server {
                port: *port,
                project_id,
                agent_id: Some(*agent),
                name: name.clone(),
                healthy: reply.is_some(),
                latency_ms: reply.map(|r| r.latency_ms),
                page: reply.is_some_and(|r| r.page),
                stopped_at: None,
            }));
        }
        for s in self
            .world
            .servers
            .values()
            .filter(|s| s.stopped_at.is_none())
        {
            if !found.iter().any(|f| f.1 == s.port) {
                changes.push(Change::Server(Server {
                    healthy: false,
                    latency_ms: None,
                    stopped_at: Some(now()),
                    ..s.clone()
                }));
            }
        }
        // Live state only: after a restart the ports may belong to anyone.
        self.apply(changes);
    }

    /// Work whose session is gone will not finish by itself, but it can be reviewed.
    fn tie_loose_ends(&mut self) {
        let open = self
            .world
            .tasks
            .values()
            .filter(|t| t.finished_at.is_none());
        let changes = open
            .filter(|t| match self.is_worker(t.agent_id) {
                true => !self.crew.is_busy(t.agent_id),
                false => self.session_of(t.agent_id).is_none(),
            })
            .map(|t| {
                let ended = self.world.agents.get(&t.agent_id).and_then(|a| a.ended_at);
                Change::Task(Task {
                    finished_at: Some(ended.unwrap_or_else(now)),
                    ..t.clone()
                })
            })
            .collect();
        self.record(changes);
    }

    /// Checks every folder with work to review, for changes made outside the agents.
    pub fn look_at_all(&self) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let queue = self.world.review_queue();
        let agents = queue
            .iter()
            .filter_map(|(t, _)| self.world.agents.get(&t.agent_id));
        let folders: HashSet<&str> = agents.map(|a| a.cwd.as_str()).collect();
        folders.into_iter().for_each(|f| recorder.look(f));
    }

    fn update_missing(&mut self) {
        let mut missing = self.missing.lock().unwrap_or_else(|e| e.into_inner());
        missing.lacking.clear();
        for task in self
            .world
            .tasks
            .values()
            .filter(|t| t.finished_at.is_none())
        {
            let Some(agent) = self.world.agents.get(&task.agent_id) else {
                continue;
            };
            // Workers have their own way back.
            let ours = self.is_worker(agent.id);
            if let Some(who) = agent.external_id.clone().filter(|_| !ours)
                && let Some((why, most)) = self.owes(task)
            {
                missing.lacking.insert(who, (task.id, why, most));
            }
        }
    }

    /// What this work lacks before it can end, and how many times to ask for it.
    pub fn owes(&self, task: &Task) -> Option<(String, u8)> {
        if !self.world.edited(task) {
            return None;
        }
        if self.settings.require_proof && self.world.verdict(task) != Verdict::Proven {
            return Some((returned(&self.world, task), MOST_RETURNS));
        }
        let agent = self.world.agents.get(&task.agent_id)?;
        // A subagent of Claude Code reports to its own lead.
        let reports = agent.parent_id.is_none() || self.is_worker(agent.id);
        let told = self.world.report(task.id).is_some_and(|r| !r.by_alibi);
        if !self.settings.ask_report || told || !reports {
            return None;
        }
        let film = match self.changed_a_screen(task) && !self.filmed(task) {
            true => {
                "A page changed: with its server running, call show_work with the steps that \
                 show it works. Then call"
            }
            false => "Call",
        };
        let ask = format!(
            "The user wants to see the result, not the process. {film} finish_report with a few \
             short points. If the tools of Alibi are not there, answer with what works now and \
             what is missing, as a short list."
        );
        Some((ask, 1))
    }

    fn changed_a_screen(&self, task: &Task) -> bool {
        let serves = self.home_page(task.agent_id).is_some();
        self.world.task_events(task).iter().any(|e| {
            let kind = e.path.as_deref().and_then(|p| p.rsplit('.').next());
            // While the project shows a page, any code may be what draws it.
            e.kind == EventKind::Edit
                && kind.is_some_and(|k| {
                    SCREENS.contains(&k) || serves && !matches!(k, "md" | "txt" | "lock")
                })
        })
    }

    /// Whether there is a recording of how it is now.
    fn filmed(&self, task: &Task) -> bool {
        let mut events = self.world.task_events(task).iter().rev();
        let changed = events
            .find(|e| e.kind == EventKind::Edit)
            .map_or(0, |e| e.at);
        let claims = self.world.claims(task.id).iter();
        claims
            .flat_map(|c| self.world.evidence(c.id))
            .any(|e| e.kind == EvidenceKind::Recording && e.created_at >= changed)
    }

    /// The page of the project that this agent's own session serves now.
    fn home_page(&self, agent: Id) -> Option<String> {
        let place = |id: Id| self.world.agents.get(&id).map(|a| a.cwd.as_str());
        let own = |s: &&Server| {
            s.page
                && s.healthy
                && s.stopped_at.is_none()
                && s.agent_id.is_some_and(|by| place(by) == place(agent))
        };
        let server = self.world.servers.values().find(own)?;
        Some(format!("http://localhost:{}", server.port))
    }

    /// An agent wants its work seen: Alibi uses the page and films it.
    pub fn film(&mut self, agent: Id, task: Option<Id>, asked: Asked) {
        let Ask::Show { claim, steps } = &asked.ask else {
            return;
        };
        let (claim, steps) = (claim.clone(), steps.clone());
        let root = self.world.agents.get(&agent).map(|a| a.cwd.clone());
        let (Some(task_id), Some(root), Some(recorder)) = (task, root, &self.recorder) else {
            return asked.answer(Err("There is no task to show yet".into()));
        };
        recorder.show(Show {
            task_id,
            root,
            claim,
            proves: true,
            steps,
            home: self.home_page(agent),
            on_shown: Box::new(move |went| {
                asked.answer(went.map(|steps| {
                    format!(
                        "{steps}\nThe user will see this recording. If a step failed, fix it \
                         and call show_work again with the same claim."
                    )
                }))
            }),
        });
    }

    /// When an agent changed a page and showed nothing, Alibi at least opens it.
    fn look_at_page(&self, task: &Task) {
        let Some(home) = self.home_page(task.agent_id).filter(|_| {
            self.settings.ask_report && self.changed_a_screen(task) && !self.filmed(task)
        }) else {
            return;
        };
        let root = self.world.agents.get(&task.agent_id).map(|a| a.cwd.clone());
        if let (Some(recorder), Some(root)) = (&self.recorder, root) {
            recorder.show(Show {
                task_id: task.id,
                root,
                claim: "How the page looks".into(),
                proves: false,
                steps: vec![ShowStep::Open(home)],
                home: None,
                on_shown: Box::new(|_| {}),
            });
        }
    }

    /// The live session where this agent can be answered: its own or the one above it.
    pub fn session_of(&self, agent: Id) -> Option<Id> {
        let mut at = Some(agent);
        while let Some(id) = at {
            if self.live.get(&id).is_some_and(|l| !l.closed) {
                return Some(id);
            }
            at = self.world.agents.get(&id)?.parent_id;
        }
        None
    }

    /// The session an agent belongs to, open or not.
    pub fn lead_of(&self, mut agent: Id) -> Id {
        while let Some(boss) = self.world.agents.get(&agent).and_then(|a| a.parent_id) {
            agent = boss;
        }
        agent
    }

    /// Whether the session is open now or one of its workers is still busy.
    pub fn is_open(&self, agent: Id) -> bool {
        if self.is_demo() {
            let live = |a: &Agent| a.state.is_live() || self.world.result(agent).is_some();
            return self.world.agents.get(&agent).is_some_and(live);
        }
        let mut workers = self.world.children(Some(agent));
        self.live.contains_key(&agent)
            || self.crew.leads(agent)
            || workers.any(|w| self.crew.is_busy(w.id))
    }

    pub fn open_session_of(&mut self, agent: Id, window: &mut Window, cx: &mut Context<Self>) {
        self.agent = Some(agent);
        self.show_agent = true;
        self.view = View::Agents;
        self.terminal = self.session_of(agent).filter(|_| !self.is_worker(agent));
        self.take_keys(window, cx);
        cx.notify();
    }

    /// Sends the keyboard to what is on screen: the open terminal, or Alibi's own shortcuts.
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminal = self.terminal.filter(|_| self.view == View::Agents);
        self.keys_for = (self.view, terminal);
        let focus = match terminal.and_then(|id| self.live.get(&id)) {
            Some(live) => live.terminal.read(cx).focus.clone(),
            None => (self.web_focus(cx).filter(|_| self.view == View::Browser))
                .unwrap_or_else(|| self.focus.clone()),
        };
        focus.focus(window, cx);
    }

    /// Whether this open session can be followed from the phone.
    pub fn can_go_to_phone(&self, id: Id) -> bool {
        let live = self.live.get(&id).filter(|l| l.ready && !l.closed);
        live.is_some_and(|l| l.program.phone_command().is_some())
    }

    /// Its terminal shows the address and a code for the camera, or lets go of the phone. The
    /// first time it asks whether to turn this on, which only the user answers.
    pub fn follow_on_phone(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.live.get(&id);
        let Some(command) = live.and_then(|l| l.program.phone_command()) else {
            return;
        };
        self.open_session_of(id, window, cx);
        self.tell(id, command.into(), cx);
    }

    /// Types a message to the agent, as the user would.
    pub fn tell(&mut self, agent: Id, text: String, cx: &mut Context<Self>) -> bool {
        if self.is_worker(agent) {
            self.problem = self.tell_worker(agent, text).err();
            return self.problem.is_none();
        }
        let session_id = self.session_of(agent);
        let Some((id, live)) = session_id.and_then(|id| Some((id, self.live.get(&id)?))) else {
            return false;
        };
        // It would take Enter as the answer to what it is asking.
        let asks = self.world.needs_you();
        if asks.iter().any(|a| self.session_of(a.id) == session_id) {
            self.problem =
                Some("It is asking you something in its terminal. Answer that first.".into());
            return false;
        }
        match live.program.told() {
            Told::Typed => {}
            Told::Asks => {
                live.receiver.tell(text);
                return true;
            }
            Told::ByHand => {
                live.session.paste(&text);
                self.problem = Some(format!(
                    "It is written in the terminal of {}. Press Enter there to send it.",
                    live.program.name()
                ));
                return true;
            }
        }
        // Without its box it shows a list or a question, and Enter would choose there.
        let Some(written) = live.box_text() else {
            self.problem = Some(
                "Its terminal is not taking messages now. Look at what it shows first.".into(),
            );
            return false;
        };
        // What is written there already would go with it.
        let written = !written.trim().is_empty();
        if written || session_id.is_some_and(|id| self.others.typing.contains(&id)) {
            self.problem = Some(
                "Something is written in its terminal and not sent. Send it or delete it first."
                    .into(),
            );
            return false;
        }
        live.session.paste(&text);
        self.press_enter(id, None, cx);
        true
    }

    /// Sends what was pasted in the box of a session, and looks whether it went. An Enter that
    /// comes too soon after a paste is one more line of it for some programs. With `only`, it
    /// sends nothing but that.
    pub fn press_enter(&self, id: Id, only: Option<String>, cx: &mut Context<Self>) {
        let Some(live) = self.live.get(&id) else {
            return;
        };
        let (session, program) = (live.session.clone(), live.program);
        cx.spawn(async move |this, cx| {
            let mut enter = Enter::new(only);
            for _ in 0..80 {
                cx.background_executor().timer(Enter::PAUSE).await;
                match enter.next(program.box_text(&session.rows())) {
                    Next::Wait => {}
                    Next::Press => session.write(b"\r"),
                    Next::Sent => return,
                    Next::Leave => break,
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.problem = Some(
                    "Your message is written in its terminal, and not sent. Look at it first."
                        .into(),
                );
                cx.notify();
            });
        })
        .detach();
    }

    /// Answers what the agent asked when it finished `task`, and lets it go on with that work.
    /// Sends one of the answers it offered, after a moment to change one's mind.
    pub fn reply_soon(
        &mut self,
        id: Id,
        answer: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = self.world.tasks.get(&id).map(|t| t.agent_id);
        let hears = move |this: &Self| {
            this.is_demo()
                || agent.is_some_and(|a| this.is_worker(a) || this.session_of(a).is_some())
        };
        // To start its session again changes the page, which should not happen later.
        if !hears(self) {
            return self.reply(id, answer, window, cx);
        }
        let at = now();
        self.unsent.insert(id, (answer.clone(), at));
        self.did(Undo::Answered(id, answer));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let wait = std::time::Duration::from_millis(crate::menu::REGRET as u64);
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.unsent.get(&id).is_none_or(|(_, since)| *since != at) {
                    return;
                }
                let Some((answer, _)) = this.unsent.remove(&id) else {
                    return;
                };
                this.done
                    .retain(|u| !matches!(u, Undo::Answered(of, _) if *of == id));
                if hears(this) {
                    this.reply(id, answer, window, cx);
                } else {
                    let why =
                        "The session ended before your answer went. It is kept in the question.";
                    this.problem = Some(why.into());
                    this.drafts.insert(Draft::Note(id, true), answer);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reply(&mut self, id: Id, answer: String, window: &mut Window, cx: &mut Context<Self>) {
        self.unsent.remove(&id);
        let (Some(mut report), Some(task)) = (
            self.world.report(id).cloned(),
            self.world.tasks.get(&id).cloned(),
        ) else {
            self.problem = Some("That work is gone, so nobody read your answer.".into());
            return;
        };
        let Some(choice) = &mut report.question else {
            self.problem = Some("It does not ask that any more. Send it back to tell it.".into());
            return;
        };
        let agent = task.agent_id;
        let text = format!("{SAME_WORK}You asked: {}\nMy answer: {answer}", choice.text);
        choice.answer = Some(answer);
        self.problem = None;
        if !self.is_demo() {
            let mut told = self.tell(agent, text.clone(), cx);
            if !told && self.problem.is_none() {
                self.resume(self.lead_of(agent), Some(text), window, cx);
                told = self.problem.is_none();
            }
            if told && self.is_worker(agent) {
                self.worker_goes_on(agent, task);
            } else if told && let Some(live) = self.live.get_mut(&agent) {
                live.translator.go_on(task);
            }
        }
        if self.problem.is_none() {
            self.record(vec![Change::Report(report)]);
        }
        cx.notify();
    }

    /// Runs again every check behind the open task.
    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)).cloned() else {
            return;
        };
        let mut checks: Vec<(Id, String)> = Vec::new();
        for claim in self.world.claims(task.id) {
            for e in self.world.evidence(claim.id).iter().rev() {
                let ours = e.level != Level::Claimed
                    && matches!(e.kind, EvidenceKind::Command | EvidenceKind::Note);
                if ours
                    && !checks
                        .iter()
                        .any(|(c, s)| *c == claim.id && *s == e.subject)
                {
                    checks.push((claim.id, e.subject.clone()));
                }
            }
        }
        if checks.is_empty() {
            self.problem = Some(
                "There is no check to run again. Send it back to ask the agent for one.".into(),
            );
        } else if self.is_demo() {
            self.problem = Some("The demo has no real project, so nothing was run.".into());
        } else if let (Some(recorder), Some(agent)) =
            (&self.recorder, self.world.agents.get(&task.agent_id))
        {
            recorder.rerun(task.id, &agent.cwd, checks);
            self.rerunning.insert(task.id);
        }
        cx.notify();
    }
}

pub type Found = (Id, u16, String, Option<servers::Reply>);

/// What an agent is told when its work comes back, by Alibi or by the user.
pub fn returned(world: &World, task: &Task) -> String {
    let mut lines = Vec::new();
    for claim in world.claims(task.id) {
        if world.is_look(claim.id) {
            continue;
        }
        let newest = world
            .evidence(claim.id)
            .iter()
            .max_by_key(|e| (e.created_at, e.id));
        match world.claim_verdict(task, claim.id) {
            Verdict::Proven => {}
            Verdict::Failed => {
                let what = newest.map_or("", |e| e.summary.as_str());
                lines.push(format!("- \"{}\": the check failed ({what}).", claim.text));
            }
            Verdict::Outdated => lines.push(format!(
                "- \"{}\": files changed after it was checked.",
                claim.text
            )),
            Verdict::Unproven => lines.push(format!("- \"{}\": nothing shows it.", claim.text)),
        }
    }
    if lines.is_empty() {
        lines.push("- You changed files, but nothing was run to check them.".into());
    }
    format!(
        "The work \"{}\" is not proven yet:\n{}\nFix what fails and run the checks again as plain commands, without pipes. If something cannot be checked, say so and explain why.",
        task.title,
        lines.join("\n")
    )
}

pub fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn server_name(command: &str, process: &str) -> String {
    let known = [
        ("vite", "Vite"),
        ("next", "Next.js"),
        ("uvicorn", "Uvicorn"),
        ("gunicorn", "Gunicorn"),
        ("webpack", "Webpack"),
        ("astro", "Astro"),
        ("manage.py", "Django"),
        ("flask", "Flask"),
        ("http.server", "Python files"),
        ("storybook", "Storybook"),
        ("postgres", "Postgres"),
    ];
    let lower = command.to_lowercase();
    known
        .iter()
        .find(|(word, _)| lower.contains(word))
        .map_or_else(
            || process.trim_end_matches(".exe").to_string(),
            |(_, name)| name.to_string(),
        )
}

pub fn window_handle(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub fn show(window: &Window, shown: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    let Some(hwnd) = window_handle(window) else {
        return;
    };
    // SAFETY: plain calls on our own open window.
    unsafe {
        let how = match shown {
            true if IsIconic(hwnd).as_bool() => SW_RESTORE,
            true => SW_SHOW,
            false => SW_HIDE,
        };
        let _ = ShowWindow(hwnd, how);
        if shown {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn flash(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    };
    let Some(hwnd) = window_handle(window) else {
        return;
    };
    let info = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: 3,
        dwTimeout: 0,
    };
    // SAFETY: the handle belongs to our own open window and the struct outlives the call.
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn enter_waits_for_the_paste_and_looks_whether_it_went() {
        let next = |enter: &mut Enter, all: &[&str]| -> Vec<Next> {
            let seen = |text: &&str| enter.next((*text != "gone").then(|| text.to_string()));
            all.iter().map(seen).collect()
        };
        use Next::*;
        // It grows, stays, and the first Enter was one more line of it.
        let mut enter = Enter::new(None);
        let said = next(&mut enter, &["", "on", "one", "one", "one", "one"]);
        assert_eq!(said, [Wait, Wait, Wait, Wait, Wait, Press]);
        let said = next(&mut enter, &["one\n", "one\n", "one\n", ""]);
        assert_eq!(said, [Wait, Wait, Press, Sent]);
        // The user writes the next one right away.
        let mut enter = Enter::new(None);
        let said = next(&mut enter, &["one", "one", "one", "one", "two"]);
        assert_eq!(said[3..], [Press, Sent]);
        // Only what a letter says, and never on and on.
        let mut enter = Enter::new(Some("one ".into()));
        assert_eq!(next(&mut enter, &["one and"; 4])[3], Leave);
        let mut enter = Enter::new(None);
        let said = next(&mut enter, &["one"; 13]);
        assert_eq!(said.iter().filter(|n| **n == Press).count(), 3);
        assert_eq!(said[12], Leave);
    }

    #[test]
    fn the_gate_stops_what_is_blocked_and_writes_it_down() {
        let missing: Arc<Mutex<Missing>> = Arc::default();
        missing.lock().unwrap().blocks = crate::lessons::made_up();
        let gate = gate(&missing, None, "C:/none", 30);
        let ask = |command: &str| {
            gate(
                &serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash",
                "session_id": "s", "tool_input": { "command": command } }),
            )
        };
        let said = ask("git push --force").unwrap();
        assert!(said.contains("the user blocked"), "{said}");
        assert_eq!(ask("git status"), None);
        let stopped = &missing.lock().unwrap().stopped;
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0].2, "Blocked: a command with git push --force");
    }
}
