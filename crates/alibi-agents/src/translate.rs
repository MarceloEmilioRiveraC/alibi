//! The common language of the programs, turned into what Alibi shows. One translator per launched
//! session. Unknown events are ignored and a missing field is never an error.

use std::collections::HashMap;

use alibi_core::{
    Agent, AgentState, Change, Claim, ClaimSource, Event, EventKind, Evidence, Id, Level, Report,
    Step, StepState, Task, Usage, new_id, now,
};
use alibi_evidence::{home, redact};
use serde::Deserialize as _;
use serde_json::Value;

use crate::Declared;
use crate::asks::{Request, visible};
use crate::pulls::Pull;

/// A shell command that finished.
#[derive(Clone, Debug, PartialEq)]
pub struct Observed {
    pub agent_id: Id,
    pub task_id: Id,
    pub event_id: Id,
    pub command: String,
    pub output: String,
    /// `None` when Claude Code does not tell.
    pub exit_code: Option<i32>,
    /// Where it started, which is not where a `cd` left the shell.
    pub cwd: String,
    pub call: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub agent_id: Id,
    pub event_id: Id,
    pub path: String,
    /// The file as it was, when Claude Code tells. It may differ from the last commit.
    pub before: Option<String>,
}

#[derive(Debug, Default)]
pub struct Translation {
    pub changes: Vec<Change>,
    pub observed: Vec<Observed>,
    pub edited: Vec<Edited>,
    /// Held hooks whose question was settled somewhere else.
    pub settled: Vec<u64>,
}

struct Actor {
    agent: Agent,
    task: Option<Task>,
    steps: Vec<Step>,
}

/// A tool call that has not come back.
struct Call {
    event: Event,
    cwd: String,
}

/// A call to the tool that launches a subagent.
struct Spawn {
    call: String,
    parent: Id,
    kind: String,
    description: String,
    model: String,
    /// The `agent_id` of the subagent, once known.
    child: Option<String>,
}

/// How a message from Alibi about unfinished work begins. It goes on with the same task.
pub const SAME_WORK: &str = "[Alibi] ";

pub struct Translator {
    main: Actor,
    usage: Usage,
    children: HashMap<String, Actor>,
    calls: HashMap<String, Call>,
    spawns: Vec<Spawn>,
    /// The turn paused for subagents and will go on by itself.
    waiting: bool,
    /// What only its screen asked, the last time.
    held: Option<String>,
    /// The last task the agent left a report of.
    reported: Option<Id>,
    /// What waits for the user, the oldest first.
    asks: Vec<Request>,
    pull: Option<Pull>,
}

impl Translator {
    /// `agent` is the session Alibi launched. Announce it yourself with `Change::Agent`.
    pub fn new(agent: Agent) -> Self {
        Self {
            main: Actor {
                agent,
                task: None,
                steps: Vec::new(),
            },
            usage: Usage::default(),
            children: HashMap::new(),
            calls: HashMap::new(),
            spawns: Vec::new(),
            waiting: false,
            held: None,
            reported: None,
            asks: Vec::new(),
            pull: None,
        }
    }

    /// The main agent's open or last task.
    pub fn task(&self) -> Option<Id> {
        self.main.task.as_ref().map(|t| t.id)
    }

    /// A message that starts with `SAME_WORK` goes on with this task, not with the last one.
    /// An agent that is busy with another task keeps that one.
    pub fn go_on(&mut self, task: Task) {
        let busy = self.main.task.as_ref();
        if busy.is_none_or(|t| t.finished_at.is_some()) {
            self.reported = Some(task.id);
            self.main.task = Some(task);
        }
    }

    pub fn translate(&mut self, payload: &Value) -> Translation {
        let mut out = Translation::default();
        let child = text(payload, "agent_id");
        let child = (!child.is_empty()).then_some(child);
        match text(payload, "hook_event_name") {
            "AlibiUsage" => {
                let usage = Usage::deserialize(&payload["usage"]).unwrap_or_default();
                self.pull = crate::pulls::read(payload);
                // It is said after every message, and mostly it is the same.
                if usage != self.usage {
                    self.usage = usage;
                    out.changes.push(Change::Usage {
                        agent_id: self.main.agent.id,
                        usage: Usage {
                            at: Some(now()),
                            ..usage
                        },
                    });
                }
            }
            "SessionStart" => self.session_start(payload, &mut out),
            "UserPromptSubmit" => self.prompt(payload, &mut out),
            "PreToolUse" => self.before_tool(child, payload, &mut out),
            "PostToolUse" => self.after_tool(child, payload, false, &mut out),
            "PostToolUseFailure" => self.after_tool(child, payload, true, &mut out),
            "PermissionRequest" => {
                let question = visible(&question(payload));
                self.ask(child, question.clone(), &mut out);
                if let Some(held) = payload["alibi_held"].as_u64() {
                    let agent_id = self.actor(child, "", &mut out).agent.id;
                    let tool = text(payload, "tool_name");
                    let input = payload["tool_input"].clone();
                    self.asks
                        .push(Request::new(held, agent_id, question, tool, input));
                }
            }
            // Nobody answered in Alibi, so now the terminal asks the same.
            "AlibiLapsed" => {
                let held = payload["alibi_held"].as_u64();
                self.asks.retain(|a| Some(a.held) != held);
            }
            "Notification" => {
                let kind = text(payload, "notification_type");
                let message = text(payload, "message");
                // An idle prompt only says the agent is waiting for the next task.
                if kind == "idle_prompt" {
                    // Nobody is working, so an open task was interrupted.
                    let open = matches!(
                        self.main.agent.state,
                        AgentState::Working | AgentState::NeedsYou
                    );
                    if open && !self.waiting {
                        self.cut_short(&mut out);
                    }
                } else if matches!(kind, "permission_prompt" | "elicitation_dialog") {
                    let message = if message.is_empty() {
                        "The agent needs your answer".to_string()
                    } else {
                        short(message, 300)
                    };
                    self.ask(child, message, &mut out);
                }
            }
            "SubagentStart" => {
                if let Some(id) = child {
                    self.child_start(id, text(payload, "agent_type"), &mut out);
                }
            }
            "SubagentStop" => {
                if let Some(id) = child {
                    self.child_stop(id, &mut out);
                }
            }
            "Stop" => self.stop(payload, &mut out),
            // The turn ended on an error of the service, so there is no `Stop`.
            "StopFailure" => {
                let why = short(text(payload, "error"), 200);
                self.stopped(&why, &mut out);
            }
            "AlibiReturned" => {
                let agent_id = self.actor(child, "", &mut out).agent.id;
                let summary = "Alibi asked it to show the result".into();
                out.changes.push(Change::Event(event(
                    agent_id,
                    EventKind::Prompt,
                    "",
                    summary,
                )));
            }
            "SessionEnd" => self.session_end(payload, &mut out),
            _ => {}
        }
        self.still_asks(&mut out);
        out
    }

    /// The open pull request of its branch.
    pub fn pull(&self) -> Option<&Pull> {
        self.pull.as_ref()
    }

    /// What waits for the user, the oldest first.
    pub fn asks(&self) -> &[Request] {
        &self.asks
    }

    /// The user answered in Alibi, or left it for the terminal.
    pub fn replied(&mut self, held: u64, in_terminal: bool) -> Translation {
        let mut out = Translation::default();
        let Some(at) = self.asks.iter().position(|a| a.held == held) else {
            return out;
        };
        let agent_id = self.asks.remove(at).agent_id;
        if in_terminal {
            return out;
        }
        match self.asks.iter().find(|a| a.agent_id == agent_id) {
            Some(next) => out.changes.push(Change::Waiting {
                agent_id,
                question: Some(next.short.clone()),
            }),
            None => {
                if let Some(actor) = self.actor_of(agent_id) {
                    set_state(&mut actor.agent, AgentState::Working, &mut out);
                }
            }
        }
        out
    }

    fn actor_of(&mut self, id: Id) -> Option<&mut Actor> {
        let mut all = std::iter::once(&mut self.main).chain(self.children.values_mut());
        all.find(|a| a.agent.id == id)
    }

    /// Other calls of the same agent can come back while one of them waits.
    fn still_asks(&mut self, out: &mut Translation) {
        let asks = std::mem::take(&mut self.asks);
        for ask in &asks {
            let Some(actor) = self.actor_of(ask.agent_id) else {
                continue;
            };
            if actor.agent.state != AgentState::NeedsYou {
                set_state(&mut actor.agent, AgentState::NeedsYou, out);
                out.changes.push(Change::Waiting {
                    agent_id: ask.agent_id,
                    question: Some(ask.short.clone()),
                });
            }
        }
        self.asks = asks;
    }

    /// These were answered in the terminal, or nobody needs the answer any more.
    fn settle(&mut self, which: impl Fn(&Request) -> bool, out: &mut Translation) {
        self.asks.retain(|a| {
            let gone = which(a);
            if gone {
                out.settled.push(a.held);
            }
            !gone
        });
    }

    /// What the agent told Alibi through MCP. It belongs to the current task of the session and
    /// is only ever `claimed`.
    pub fn declared(&mut self, declared: Declared) -> Vec<Change> {
        let mut out = Translation::default();
        match declared {
            Declared::Plan(texts, current) => {
                let old = std::mem::take(&mut self.main.steps);
                for (i, text) in texts.into_iter().enumerate() {
                    let key = i.to_string();
                    let mut step = old
                        .iter()
                        .find(|s| s.text == text)
                        .cloned()
                        .unwrap_or(Step {
                            key: String::new(),
                            text,
                            state: StepState::Todo,
                            started_at: None,
                            ended_at: None,
                        });
                    step.key = key;
                    let state = match i.cmp(&current) {
                        std::cmp::Ordering::Less => StepState::Done,
                        std::cmp::Ordering::Equal => StepState::Doing,
                        std::cmp::Ordering::Greater => StepState::Todo,
                    };
                    move_to(&mut step, state.as_str(), now());
                    self.main.steps.push(step);
                }
                out.changes.push(Change::Plan {
                    agent_id: self.main.agent.id,
                    steps: self.main.steps.clone(),
                });
            }
            Declared::Report(report) => {
                let task_id = ensure_task(&mut self.main, &mut out);
                self.reported = Some(task_id);
                out.changes
                    .push(Change::Report(Report { task_id, ..report }));
            }
            Declared::Claim { claim_id, text } => {
                let task_id = ensure_task(&mut self.main, &mut out);
                out.changes.push(Change::Claim(Claim {
                    id: claim_id,
                    task_id,
                    text: redact(&text),
                    source: ClaimSource::Agent,
                }));
            }
            Declared::Evidence {
                claim_id,
                kind,
                passed,
                summary,
                subject,
            } => out.changes.push(Change::Evidence(Evidence {
                id: new_id(),
                claim_id,
                kind,
                level: Level::Claimed,
                passed,
                tree_hash: String::new(),
                summary: redact(&summary),
                subject: redact(&subject),
                blob: None,
                created_at: now(),
            })),
        }
        out.changes
    }

    /// It shows a question before it says anything, like whether to trust the folder.
    pub fn held(&mut self, question: &str) -> Translation {
        let mut out = Translation::default();
        self.ask(None, question.into(), &mut out);
        // It says that it began while its question is still there. That is one question.
        if self.held.replace(question.into()).as_deref() == Some(question) {
            let again = |c: &Change| matches!(c, Change::Event(_));
            out.changes.retain(|c| !again(c));
        }
        out
    }

    /// The user answered in its terminal, so whoever asked goes on.
    pub fn answered(&mut self) -> Translation {
        let mut out = Translation::default();
        for actor in std::iter::once(&mut self.main).chain(self.children.values_mut()) {
            if actor.agent.state == AgentState::NeedsYou {
                set_state(&mut actor.agent, AgentState::Working, &mut out);
            }
        }
        out
    }

    fn session_start(&mut self, payload: &Value, out: &mut Translation) {
        if self.main.agent.state == AgentState::NeedsYou {
            set_state(&mut self.main.agent, AgentState::Starting, out);
        }
        let agent = &mut self.main.agent;
        let id = text(payload, "session_id");
        if !id.is_empty() {
            agent.external_id = Some(id.to_string());
        }
        let model = text(payload, "model");
        if !model.is_empty() {
            agent.model = model.to_string();
        }
        out.changes.push(Change::Agent(agent.clone()));
        // It is open and nobody asked it for anything yet. It also says it in the middle of a
        // piece of work, when it makes room in its memory.
        if agent.state == AgentState::Starting {
            set_state(agent, AgentState::Done, out);
        }
    }

    fn prompt(&mut self, payload: &Value, out: &mut Translation) {
        let prompt = text(payload, "prompt");
        self.waiting = false;
        set_state(&mut self.main.agent, AgentState::Working, out);
        // Claude Code feeds a subagent's report back as a prompt: that is not a new task.
        let internal = ["<agent-message", "<task-notification", SAME_WORK]
            .iter()
            .any(|start| prompt.starts_with(start));
        if internal && let Some(task) = &mut self.main.task {
            task.finished_at = None;
            out.changes.push(Change::Task(task.clone()));
            return;
        }
        let title = if let Some(rest) = prompt.strip_prefix(SAME_WORK) {
            title(rest)
        } else if internal {
            "Background work".to_string()
        } else {
            title(prompt)
        };
        let agent_id = self.main.agent.id;
        self.cut_short(out);
        set_state(&mut self.main.agent, AgentState::Working, out);
        start_task(&mut self.main, title.clone(), out);
        if !internal {
            out.changes
                .push(Change::Event(event(agent_id, EventKind::Prompt, "", title)));
        }
    }

    /// The agent an event belongs to. A subagent we missed the start of is added here.
    fn actor(&mut self, child: Option<&str>, kind: &str, out: &mut Translation) -> &mut Actor {
        match child {
            None => &mut self.main,
            Some(id) => {
                if !self.children.contains_key(id) {
                    self.child_start(id, kind, out);
                }
                self.children.get_mut(id).unwrap_or(&mut self.main)
            }
        }
    }

    fn before_tool(&mut self, child: Option<&str>, payload: &Value, out: &mut Translation) {
        let tool = text(payload, "tool_name");
        // The subagent's internal way to return its report.
        if tool == "SubagentHandback" {
            return;
        }
        let input = &payload["tool_input"];
        let call = text(payload, "tool_use_id").to_string();
        let model = text(payload, "model");
        let cwd = text(payload, "cwd");
        let place = child.map(|_| home(&self.main.agent.cwd, cwd));
        let actor = self.actor(child, text(payload, "agent_type"), out);
        // A subagent may be given a git worktree of its own.
        if let Some(place) = place.filter(|p| *p != actor.agent.cwd)
            && home(&actor.agent.cwd, cwd) != actor.agent.cwd
        {
            actor.agent.cwd = place;
            out.changes.push(Change::Agent(actor.agent.clone()));
        }
        if !model.is_empty() && actor.agent.model != model {
            actor.agent.model = model.to_string();
            out.changes.push(Change::Agent(actor.agent.clone()));
        }
        set_state(&mut actor.agent, AgentState::Working, out);
        let agent_id = actor.agent.id;
        ensure_task(actor, out);
        // Keeping its own plan is not work: the plan shows it.
        if is_plan(tool) {
            return;
        }

        let (kind, path, summary) = describe(tool, input);
        // An edit counts once it is made: the user may still say no.
        let kind = match kind {
            EventKind::Edit => EventKind::Run,
            kind => kind,
        };
        let mut event = event(agent_id, kind, tool, summary);
        event.path = path.map(Into::into);
        out.changes.push(Change::Event(event.clone()));
        if is_spawn(tool) {
            self.spawns.push(Spawn {
                call: call.clone(),
                parent: agent_id,
                kind: text(input, "subagent_type").to_string(),
                description: short(text(input, "description"), 80),
                model: text(input, "model").to_string(),
                child: None,
            });
        }
        if !call.is_empty() {
            let cwd = cwd.to_string();
            self.calls.insert(call, Call { event, cwd });
        }
    }

    fn after_tool(
        &mut self,
        child: Option<&str>,
        payload: &Value,
        failed: bool,
        out: &mut Translation,
    ) {
        let tool = text(payload, "tool_name");
        if tool == "SubagentHandback" {
            return;
        }
        let input = &payload["tool_input"];
        let response = &payload["tool_response"];
        let call = text(payload, "tool_use_id");
        let actor = self.actor(child, text(payload, "agent_type"), out);
        if actor.agent.state == AgentState::NeedsYou {
            set_state(&mut actor.agent, AgentState::Working, out);
        }
        let agent_id = actor.agent.id;
        let task_id = ensure_task(actor, out);
        let same = self.asks.iter();
        let same = same.filter(|a| a.agent_id == agent_id && a.is(tool, input));
        if let Some(held) = same.map(|a| a.held).next() {
            self.settle(|a| a.held == held, out);
        }
        let actor = self.actor(child, "", out);
        if is_plan(tool) {
            if !failed && plan(&mut actor.steps, tool, input, response) {
                let steps = actor.steps.clone();
                out.changes.push(Change::Plan { agent_id, steps });
            }
            return;
        }

        let took = payload["duration_ms"].as_i64().unwrap_or(0);
        let (kind, path, summary) = describe(tool, input);
        let (mut event, cwd) = match self.calls.remove(call) {
            Some(call) => (call.event, call.cwd),
            // Its start was missed.
            None => {
                let mut event = event(agent_id, kind, tool, summary);
                event.path = path.map(Into::into);
                event.at -= took;
                (event, text(payload, "cwd").to_string())
            }
        };
        event.kind = kind;
        event.duration_ms = took;

        let error = text(payload, "error");
        let exit = exit_code(tool, response, failed, error);
        if failed {
            event.kind = EventKind::Error;
            let why = match exit {
                Some(code) => format!("exit code {code}"),
                None => short(error, 80),
            };
            event.summary = format!("{} ({why})", event.summary).into();
        }
        let event_id = event.id;
        out.changes.push(Change::Event(event));

        let command = text(input, "command");
        let background = !response["backgroundTaskId"].is_null();
        if matches!(tool, "Bash" | "PowerShell") && !command.is_empty() && !background {
            let output = if failed {
                let rest = error.split_once('\n').filter(|_| exit.is_some());
                rest.map_or(error, |(_, rest)| rest).to_string()
            } else {
                [text(response, "stdout"), text(response, "stderr")]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            out.observed.push(Observed {
                agent_id,
                task_id,
                event_id,
                command: command.to_string(),
                output,
                exit_code: exit,
                cwd,
                call: call.to_string(),
            });
        }
        if let Some(path) = edited_path(tool, input).filter(|_| !failed) {
            out.edited.push(Edited {
                agent_id,
                event_id,
                path,
                before: response["originalFile"].as_str().map(Into::into),
            });
        }
        if is_spawn(tool) {
            self.spawned(call, response, failed, out);
        }
    }

    /// The launch tool answered: for a background subagent this is where its id appears.
    fn spawned(&mut self, call: &str, response: &Value, failed: bool, out: &mut Translation) {
        let Some(at) = self.spawns.iter().position(|s| s.call == call) else {
            return;
        };
        let id = text(response, "agentId").to_string();
        if failed || id.is_empty() {
            self.spawns.remove(at);
            return;
        }
        let spawn = &mut self.spawns[at];
        let model = text(response, "resolvedModel");
        if !model.is_empty() {
            spawn.model = model.to_string();
        }
        spawn.child = Some(id.clone());
        // It may have started already, under a provisional name.
        if let Some(actor) = self.children.get_mut(&id) {
            if !spawn.description.is_empty() && actor.agent.name != spawn.description {
                actor.agent.name = spawn.description.clone();
                out.changes.push(Change::Agent(actor.agent.clone()));
                if let Some(task) = &mut actor.task {
                    task.title = spawn.description.clone();
                    out.changes.push(Change::Task(task.clone()));
                }
            }
            self.spawns.remove(at);
        }
    }

    fn child_start(&mut self, id: &str, kind: &str, out: &mut Translation) {
        if let Some(actor) = self.children.get_mut(id) {
            set_state(&mut actor.agent, AgentState::Working, out);
            if let Some(task) = actor.task.as_mut().filter(|t| t.finished_at.is_some()) {
                task.finished_at = None;
                out.changes.push(Change::Task(task.clone()));
            }
            return;
        }
        let by_id = self
            .spawns
            .iter()
            .position(|s| s.child.as_deref() == Some(id));
        let at = by_id.or_else(|| {
            self.spawns
                .iter()
                .position(|s| s.child.is_none() && (s.kind == kind || s.kind.is_empty()))
        });
        let spawn = at.map(|at| {
            if by_id.is_some() {
                self.spawns.remove(at)
            } else {
                // Keep it until the launch tool answers, which confirms or corrects the match.
                let s = &mut self.spawns[at];
                s.child = Some(id.to_string());
                Spawn {
                    call: s.call.clone(),
                    parent: s.parent,
                    kind: s.kind.clone(),
                    description: s.description.clone(),
                    model: s.model.clone(),
                    child: s.child.clone(),
                }
            }
        });
        let name = spawn
            .as_ref()
            .map(|s| s.description.clone())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| {
                if kind.is_empty() {
                    "Subagent".into()
                } else {
                    kind.into()
                }
            });
        let main = &self.main.agent;
        let agent = Agent {
            id: new_id(),
            project_id: main.project_id,
            parent_id: Some(spawn.as_ref().map_or(main.id, |s| s.parent)),
            name: name.clone(),
            kind: main.kind.clone(),
            model: spawn.map(|s| s.model).unwrap_or_default(),
            is_local: main.is_local,
            cwd: main.cwd.clone(),
            state: AgentState::Working,
            external_id: Some(id.to_string()),
            started_at: now(),
            ended_at: None,
        };
        out.changes.push(Change::Agent(agent.clone()));
        let mut actor = Actor {
            agent,
            task: None,
            steps: Vec::new(),
        };
        start_task(&mut actor, name, out);
        self.children.insert(id.to_string(), actor);
    }

    fn child_stop(&mut self, id: &str, out: &mut Translation) {
        if let Some(actor) = self.children.get_mut(id) {
            let agent = actor.agent.id;
            finish(actor, EventKind::Done, "Says it finished", out);
            self.drop_calls(agent, out);
        }
    }

    /// The turn ended without a word from the agent. What it did is still there to review.
    fn cut_short(&mut self, out: &mut Translation) {
        self.stopped("", out);
    }

    fn stopped(&mut self, why: &str, out: &mut Translation) {
        if self
            .main
            .task
            .as_ref()
            .is_some_and(|t| t.finished_at.is_none())
        {
            let how = match why {
                "" => "Stopped before finishing".to_string(),
                why => format!("Stopped before finishing: {why}"),
            };
            finish(&mut self.main, EventKind::Error, &how, out);
        }
        self.drop_calls(self.main.agent.id, out);
    }

    /// Calls that never came back were refused or interrupted.
    fn drop_calls(&mut self, agent: Id, out: &mut Translation) {
        self.settle(|a| a.agent_id == agent, out);
        self.calls.retain(|_, call| {
            let own = call.event.agent_id == agent;
            if own {
                let mut event = call.event.clone();
                event.kind = EventKind::Error;
                event.summary = format!("{} (not done)", event.summary).into();
                out.changes.push(Change::Event(event));
            }
            !own
        });
    }

    fn ask(&mut self, child: Option<&str>, question: String, out: &mut Translation) {
        let actor = self.actor(child, "", out);
        let waiting = actor.agent.state == AgentState::NeedsYou;
        set_state(&mut actor.agent, AgentState::NeedsYou, out);
        let agent_id = actor.agent.id;
        // A notification after a permission request says the same thing in vaguer words.
        if waiting {
            return;
        }
        out.changes.push(Change::Waiting {
            agent_id,
            question: Some(question.clone()),
        });
        out.changes.push(Change::Event(event(
            agent_id,
            EventKind::Waiting,
            "",
            question,
        )));
    }

    fn stop(&mut self, payload: &Value, out: &mut Translation) {
        self.waiting = waits_for_subagents(payload);
        if !self.waiting {
            let said = points(text(payload, "last_assistant_message"));
            if let Some(task_id) = self.task().filter(|t| self.reported != Some(*t))
                && !said.is_empty()
            {
                out.changes.push(Change::Report(Report {
                    task_id,
                    done: said,
                    by_alibi: true,
                    ..Default::default()
                }));
            }
            finish(&mut self.main, EventKind::Done, "Says it finished", out);
            self.drop_calls(self.main.agent.id, out);
        }
    }

    fn session_end(&mut self, payload: &Value, out: &mut Translation) {
        // `/clear` and `/resume` end a conversation, not the program.
        if matches!(text(payload, "reason"), "clear" | "resume") {
            return;
        }
        for actor in self.children.values_mut() {
            if actor.agent.state.is_live() {
                set_state(&mut actor.agent, AgentState::Closed, out);
            }
        }
        set_state(&mut self.main.agent, AgentState::Closed, out);
        self.settle(|_| true, out);
    }
}

/// With a subagent still running, Claude Code comes back to the task on its own.
pub fn waits_for_subagents(stop: &Value) -> bool {
    stop["background_tasks"].as_array().is_some_and(|tasks| {
        tasks
            .iter()
            .any(|t| text(t, "type") == "subagent" && text(t, "status") == "running")
    })
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn set_state(agent: &mut Agent, state: AgentState, out: &mut Translation) {
    if agent.state == state {
        return;
    }
    let at = now();
    agent.state = state;
    agent.ended_at = (!state.is_live()).then_some(at);
    out.changes.push(Change::AgentState {
        agent_id: agent.id,
        state,
        at,
    });
}

fn start_task(actor: &mut Actor, title: String, out: &mut Translation) -> Id {
    let task = Task {
        id: new_id(),
        agent_id: actor.agent.id,
        title,
        created_at: now(),
        finished_at: None,
        reviewed_at: None,
        outcome: None,
    };
    let id = task.id;
    out.changes.push(Change::Task(task.clone()));
    actor.task = Some(task);
    id
}

fn ensure_task(actor: &mut Actor, out: &mut Translation) -> Id {
    match &actor.task {
        Some(task) => task.id,
        None => start_task(actor, "Session".into(), out),
    }
}

fn finish(actor: &mut Actor, kind: EventKind, how: &str, out: &mut Translation) {
    set_state(&mut actor.agent, AgentState::Done, out);
    if let Some(task) = actor.task.as_mut().filter(|t| t.finished_at.is_none()) {
        task.finished_at = Some(now());
        out.changes.push(Change::Task(task.clone()));
        out.changes
            .push(Change::Event(event(actor.agent.id, kind, "", how.into())));
    }
}

fn event(agent_id: Id, kind: EventKind, tool: &str, summary: String) -> Event {
    Event {
        id: new_id(),
        agent_id,
        at: now(),
        duration_ms: 0,
        kind,
        tool: tool.into(),
        path: None,
        summary: summary.into(),
    }
}

fn is_plan(tool: &str) -> bool {
    matches!(
        tool,
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet"
    )
}

/// Follows the list the agent keeps for itself. Returns whether it changed.
fn plan(steps: &mut Vec<Step>, tool: &str, input: &Value, response: &Value) -> bool {
    let at = now();
    let step = |key: String, text: &str| Step {
        key,
        text: short(text, 200),
        state: StepState::Todo,
        started_at: None,
        ended_at: None,
    };
    match tool {
        "TodoWrite" => {
            let Some(todos) = input["todos"].as_array() else {
                return false;
            };
            let old = std::mem::take(steps);
            for todo in todos {
                let words = text(todo, "content");
                let known = old.iter().find(|s| s.key == words).cloned();
                let mut step = known.unwrap_or_else(|| step(words.into(), words));
                move_to(&mut step, text(todo, "status"), at);
                steps.push(step);
            }
            *steps != old
        }
        "TaskCreate" => {
            let id = &response["task"]["id"];
            let id = id.as_str().map_or_else(|| id.to_string(), Into::into);
            // Everything before was done, so this begins another plan.
            if steps.iter().all(|s| s.state == StepState::Done) {
                steps.clear();
            }
            steps.push(step(id, text(input, "subject")));
            true
        }
        "TaskUpdate" => {
            let id = ["taskId", "task_id", "id"]
                .into_iter()
                .map(|key| &input[key])
                .find(|id| !id.is_null())
                .map(|id| id.as_str().map_or_else(|| id.to_string(), Into::into));
            let Some(place) = steps.iter().position(|s| Some(&s.key) == id.as_ref()) else {
                return false;
            };
            if text(input, "status") == "deleted" {
                steps.remove(place);
                return true;
            }
            let words = text(input, "subject");
            if !words.is_empty() {
                steps[place].text = short(words, 200);
            }
            move_to(&mut steps[place], text(input, "status"), at);
            true
        }
        _ => false,
    }
}

fn move_to(step: &mut Step, state: &str, at: i64) {
    let Some(state) = StepState::parse(state).filter(|s| *s != step.state) else {
        return;
    };
    step.state = state;
    if state != StepState::Todo {
        step.started_at.get_or_insert(at);
    }
    step.ended_at = (state == StepState::Done).then_some(at);
}

fn is_spawn(tool: &str) -> bool {
    matches!(tool, "Agent" | "Task")
}

fn edited_path(tool: &str, input: &Value) -> Option<String> {
    let key = match tool {
        "Write" | "Edit" | "MultiEdit" => "file_path",
        "NotebookEdit" => "notebook_path",
        _ => return None,
    };
    input[key].as_str().map(str::to_string)
}

fn describe(tool: &str, input: &Value) -> (EventKind, Option<String>, String) {
    let path = ["file_path", "notebook_path", "path"]
        .into_iter()
        .find_map(|key| input[key].as_str())
        .map(str::to_string);
    let kind = match tool {
        "Read" | "Glob" | "Grep" | "WebFetch" | "WebSearch" | "Skill" | "ToolSearch" => {
            EventKind::Read
        }
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => EventKind::Edit,
        _ => EventKind::Run,
    };
    let what = [
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "skill",
        "description",
    ]
    .into_iter()
    .find_map(|key| input[key].as_str());
    let summary = match what {
        Some(what) if is_spawn(tool) => format!("Subagent: {}", short(what, 200)),
        Some(what) if matches!(tool, "Bash" | "PowerShell") => short(what, 200),
        Some(what) if path.as_deref() == Some(what) => {
            format!("{tool} {}", what.replace('\\', "/"))
        }
        Some(what) => format!("{tool} {}", short(what, 200)),
        // `mcp__server__some_tool`
        None => match tool.strip_prefix("mcp__").and_then(|t| t.split_once("__")) {
            Some((server, tool)) => format!("{server}: {}", tool.replace('_', " ")),
            None => tool.to_string(),
        },
    };
    (kind, path, summary)
}

fn question(payload: &Value) -> String {
    let tool = text(payload, "tool_name");
    let input = &payload["tool_input"];
    if let Some(asked) = input["questions"][0]["question"].as_str() {
        return short(asked, 300);
    }
    if tool == "ExitPlanMode" {
        return "Approve the plan?".into();
    }
    let target = ["command", "file_path", "url", "description"]
        .into_iter()
        .find_map(|key| input[key].as_str());
    match (tool, target) {
        ("", _) => "Allow this action?".into(),
        (tool, None) => format!("Allow {tool}?"),
        (tool, Some(target)) => format!("Allow {tool}: {}?", short(target, 200)),
    }
}

/// Claude Code puts the exit code of a failed command in the first line of `error`. A command
/// that succeeded exited 0, unless Claude Code had to interpret a non-zero code.
fn exit_code(tool: &str, response: &Value, failed: bool, error: &str) -> Option<i32> {
    if failed {
        let first = error.lines().next()?;
        return first.strip_prefix("Exit code ")?.trim().parse().ok();
    }
    let certain = matches!(tool, "Bash" | "PowerShell")
        && response.is_object()
        && response["returnCodeInterpretation"].is_null()
        && response["backgroundTaskId"].is_null()
        && response["interrupted"] != true;
    certain.then_some(0)
}

fn title(prompt: &str) -> String {
    // Who sent it is in the step itself. The title says what it is about.
    let prompt = match prompt.split_once("through Alibi") {
        Some((from, rest)) if from.contains(" from the program \"") => {
            rest.split_once(": ").map_or(prompt, |(_, what)| what)
        }
        _ => prompt,
    };
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty());
    line.map_or_else(|| "Untitled task".into(), |l| short(l, 80))
}

/// The last message in a few points, for an agent that left no report: its list if it wrote
/// one, or else how it begins.
fn points(message: &str) -> Vec<String> {
    let clean = |line: &str| {
        let line = line.trim_start_matches(['-', '*', '#', ' ', '\u{2022}']);
        short(&line.replace("**", "").replace('`', ""), 180)
    };
    let lines = || message.lines().map(str::trim).filter(|l| !l.is_empty());
    let listed = |l: &&str| l.starts_with("- ") || l.starts_with("* ");
    let list: Vec<String> = lines().filter(listed).take(4).map(clean).collect();
    if list.is_empty() {
        lines().take(1).map(clean).collect()
    } else {
        list
    }
}

/// The first line without secrets, cut to `max` characters.
fn short(text: &str, max: usize) -> String {
    let line = redact(text.lines().next().unwrap_or_default());
    if line.chars().count() <= max {
        return line;
    }
    let mut cut: String = line.chars().take(max - 3).collect();
    cut.push_str("...");
    cut
}
