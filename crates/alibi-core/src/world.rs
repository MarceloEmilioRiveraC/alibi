//! Everything on screen comes from here. The simulator, the saved history and the live agents
//! all speak through `Change`, so the window never knows which one it is showing.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change {
    Project(Project),
    /// Adds the agent, or replaces what was known about it.
    Agent(Agent),
    AgentState {
        agent_id: Id,
        state: AgentState,
        at: Millis,
    },
    /// What the agent waits for, in its own words. `None` clears it.
    Waiting {
        agent_id: Id,
        question: Option<String>,
    },
    Task(Task),
    /// The whole plan of an agent, each time it changes.
    Plan {
        agent_id: Id,
        steps: Vec<Step>,
    },
    Report(Report),
    Claim(Claim),
    Evidence(Evidence),
    Event(Event),
    Server(Server),
    Usage {
        agent_id: Id,
        usage: Usage,
    },
    /// The files under this folder changed: evidence with another fingerprint is now out of date.
    Tree {
        cwd: String,
        hash: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub working: usize,
    pub needs_you: usize,
    pub finished: usize,
    pub failed: usize,
}

#[derive(Default)]
pub struct World {
    pub projects: BTreeMap<Id, Project>,
    pub agents: BTreeMap<Id, Agent>,
    pub tasks: BTreeMap<Id, Task>,
    pub servers: BTreeMap<u16, Server>,
    waiting: HashMap<Id, String>,
    usage: HashMap<Id, Usage>,
    plans: HashMap<Id, Vec<Step>>,
    reports: HashMap<Id, Report>,
    claims: BTreeMap<Id, Vec<Claim>>,
    evidence: HashMap<Id, Vec<Evidence>>,
    events: HashMap<Id, Vec<Event>>,
    trees: HashMap<String, String>,
}

impl World {
    pub fn apply(&mut self, change: Change) {
        match change {
            Change::Project(p) => {
                self.projects.insert(p.id, p);
            }
            Change::Agent(a) => {
                self.agents.insert(a.id, a);
            }
            Change::AgentState {
                agent_id,
                state,
                at,
            } => {
                if let Some(agent) = self.agents.get_mut(&agent_id) {
                    agent.state = state;
                    agent.ended_at = (!state.is_live()).then_some(at);
                }
                if state != AgentState::NeedsYou {
                    self.waiting.remove(&agent_id);
                }
            }
            Change::Waiting { agent_id, question } => {
                match question {
                    Some(q) => self.waiting.insert(agent_id, q),
                    None => self.waiting.remove(&agent_id),
                };
            }
            Change::Task(t) => {
                self.tasks.insert(t.id, t);
            }
            Change::Plan { agent_id, steps } => {
                self.plans.insert(agent_id, steps);
            }
            Change::Report(r) => {
                self.reports.insert(r.task_id, r);
            }
            Change::Claim(c) => upsert(self.claims.entry(c.task_id).or_default(), c, |c| c.id),
            Change::Evidence(e) => {
                upsert(self.evidence.entry(e.claim_id).or_default(), e, |e| e.id)
            }
            Change::Event(e) => {
                // An event keeps its `at`, so an update is found among the ones of that moment.
                let events = self.events.entry(e.agent_id).or_default();
                let first = events.partition_point(|known| known.at < e.at);
                let after = events.partition_point(|known| known.at <= e.at);
                match events[first..after].iter().position(|k| k.id == e.id) {
                    Some(at) => events[first + at] = e,
                    None => events.insert(after, e),
                }
            }
            Change::Server(s) => {
                self.servers.insert(s.port, s);
            }
            Change::Usage { agent_id, usage } => {
                self.usage.insert(agent_id, usage);
            }
            Change::Tree { cwd, hash } => {
                self.trees.insert(cwd, hash);
            }
        }
    }

    pub fn claims(&self, task: Id) -> &[Claim] {
        self.claims.get(&task).map_or(&[], Vec::as_slice)
    }

    pub fn evidence(&self, claim: Id) -> &[Evidence] {
        self.evidence.get(&claim).map_or(&[], Vec::as_slice)
    }

    /// Oldest first.
    pub fn events(&self, agent: Id) -> &[Event] {
        self.events.get(&agent).map_or(&[], Vec::as_slice)
    }

    pub fn question(&self, agent: Id) -> Option<&str> {
        self.waiting.get(&agent).map(String::as_str)
    }

    pub fn plan(&self, agent: Id) -> &[Step] {
        self.plans.get(&agent).map_or(&[], Vec::as_slice)
    }

    pub fn report(&self, task: Id) -> Option<&Report> {
        self.reports.get(&task)
    }

    /// The last thing an agent finished and nobody has accepted yet.
    pub fn result(&self, agent: Id) -> Option<&Task> {
        let own = || {
            let all = self.tasks.values().rev();
            all.filter(move |t| t.agent_id == agent)
        };
        // While it works on something else, the last result is not where it stands.
        own().next()?.finished_at?;
        // A short exchange after the work does not hide it.
        own().take_while(|t| t.reviewed_at.is_none()).find(|t| {
            self.reports.get(&t.id).is_some_and(|r| !r.by_alibi)
                || !self.claims(t.id).is_empty()
                || self.edited(t)
        })
    }

    /// The decision an agent left for the user when it finished.
    pub fn decision(&self, agent: Id) -> Option<&Choice> {
        let choice = self.report(self.result(agent)?.id)?.question.as_ref()?;
        choice.answer.is_none().then_some(choice)
    }

    /// The step an agent is on, or the next one it will take.
    pub fn current_step(&self, agent: Id) -> Option<(usize, &Step)> {
        let steps = self.plan(agent).iter().enumerate();
        let mut open = steps.filter(|(_, s)| s.state != StepState::Done);
        open.clone()
            .find(|(_, s)| s.state == StepState::Doing)
            .or_else(|| open.next())
    }

    /// The step of its boss's plan that was under way when this agent was launched.
    pub fn step_served(&self, agent: &Agent) -> Option<usize> {
        let plan = self.plan(agent.parent_id?);
        plan.iter().rposition(|s| {
            s.started_at.is_some_and(|at| at <= agent.started_at)
                && s.ended_at.is_none_or(|at| agent.started_at <= at)
        })
    }

    pub fn usage(&self, agent: Id) -> Usage {
        self.usage.get(&agent).copied().unwrap_or_default()
    }

    fn tree(&self, task: &Task) -> &str {
        let cwd = self
            .agents
            .get(&task.agent_id)
            .map(|a| a.cwd.as_str())
            .unwrap_or_default();
        self.trees.get(cwd).map_or("", String::as_str)
    }

    pub fn verdict(&self, task: &Task) -> Verdict {
        verdict(
            self.claims(task.id).iter().map(|c| self.evidence(c.id)),
            self.tree(task),
        )
    }

    pub fn claim_verdict(&self, task: &Task, claim: Id) -> Verdict {
        claim_verdict(self.evidence(claim), self.tree(task))
    }

    /// Whether this claim is only a page to look at, which Alibi opened by itself.
    pub fn is_look(&self, claim: Id) -> bool {
        crate::verdict::is_look(self.evidence(claim))
    }

    /// The steps of one task, oldest first.
    pub fn task_events(&self, task: &Task) -> &[Event] {
        let events = self.events(task.agent_id);
        let end = task.finished_at.unwrap_or(Millis::MAX);
        let first = events.partition_point(|e| e.at < task.created_at);
        let after = events.partition_point(|e| e.at <= end);
        &events[first.min(after)..after]
    }

    /// Whether it changed files. An answered question did not, so there is nothing to review.
    pub fn edited(&self, task: &Task) -> bool {
        let home = self.agents.get(&task.agent_id).map_or("", |a| &a.cwd);
        self.task_events(task).iter().any(|e| {
            e.kind == EventKind::Edit && !e.path.as_deref().is_some_and(|p| is_scratch(p, home))
        })
    }

    /// Finished work that made a claim or changed files, and that you have not reviewed. The most
    /// urgent first, then the oldest.
    pub fn review_queue(&self) -> Vec<(&Task, Verdict)> {
        let mut queue: Vec<_> = self
            .tasks
            .values()
            .filter(|t| t.finished_at.is_some() && t.reviewed_at.is_none())
            .filter(|t| {
                let told = self.reports.get(&t.id).is_some_and(|r| !r.by_alibi);
                told || !self.claims(t.id).is_empty() || self.edited(t)
            })
            .map(|t| (t, self.verdict(t)))
            .collect();
        queue.sort_by_key(|(t, v)| {
            let urgency = match v {
                Verdict::Failed => 0,
                Verdict::Unproven => 1,
                Verdict::Outdated => 2,
                Verdict::Proven => 3,
            };
            (urgency, t.finished_at)
        });
        queue
    }

    /// Agents that wait for an answer, the longest wait first.
    pub fn needs_you(&self) -> Vec<&Agent> {
        self.agents
            .values()
            .filter(|a| a.state == AgentState::NeedsYou)
            .collect()
    }

    pub fn children(&self, parent: Option<Id>) -> impl Iterator<Item = &Agent> {
        self.agents.values().filter(move |a| a.parent_id == parent)
    }

    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for agent in self.agents.values() {
            match agent.state {
                AgentState::Starting | AgentState::Working => counts.working += 1,
                AgentState::NeedsYou => counts.needs_you += 1,
                AgentState::Done | AgentState::Closed => counts.finished += 1,
                AgentState::Failed => counts.failed += 1,
            }
        }
        counts
    }
}

/// Plans, notes and temporary files outside the project. Another project's code is not.
fn is_scratch(path: &str, home: &str) -> bool {
    let plain = |s: &str| s.replace('\\', "/").to_lowercase();
    let (path, home) = (plain(path), plain(home));
    let notes = path.contains("/.claude/") && !path.contains("/.claude/worktrees/");
    (notes || path.contains("/appdata/local/temp/") || path.starts_with("/tmp/"))
        && !path.starts_with(&format!("{home}/"))
}

fn upsert<T>(list: &mut Vec<T>, item: T, id: impl Fn(&T) -> Id) {
    match list.iter().position(|known| id(known) == id(&item)) {
        Some(at) => list[at] = item,
        None => list.push(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: Id, agent_id: Id) -> Task {
        Task {
            id,
            agent_id,
            title: format!("task {id}"),
            created_at: id,
            finished_at: Some(id),
            reviewed_at: None,
        }
    }

    fn agent(id: Id) -> Agent {
        Agent {
            id,
            project_id: 1,
            parent_id: None,
            name: String::new(),
            kind: "claude".into(),
            model: String::new(),
            is_local: false,
            cwd: "C:/work".into(),
            state: AgentState::Working,
            external_id: None,
            started_at: 0,
            ended_at: None,
        }
    }

    fn proof(world: &mut World, task_id: Id, passed: bool, tree: &str) {
        let claim = Claim {
            id: task_id * 10,
            task_id,
            text: String::new(),
            source: ClaimSource::Agent,
        };
        world.apply(Change::Claim(claim));
        world.apply(Change::Evidence(Evidence {
            id: task_id * 100,
            claim_id: task_id * 10,
            kind: EvidenceKind::Command,
            level: Level::Observed,
            passed,
            tree_hash: tree.into(),
            summary: String::new(),
            subject: "test".into(),
            blob: None,
            created_at: 1,
        }));
    }

    #[test]
    fn a_file_change_makes_proof_out_of_date_and_reorders_the_queue() {
        let mut world = World::default();
        world.apply(Change::Agent(agent(1)));
        for id in 1..=3 {
            world.apply(Change::Task(task(id, 1)));
        }
        world.apply(Change::Tree {
            cwd: "C:/work".into(),
            hash: "a".into(),
        });
        world.apply(Change::Claim(Claim {
            id: 20,
            task_id: 2,
            text: "Faster".into(),
            source: ClaimSource::Agent,
        }));
        proof(&mut world, 1, true, "a");
        proof(&mut world, 3, false, "a");
        let order = |w: &World| {
            w.review_queue()
                .iter()
                .map(|(t, v)| (t.id, *v))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(&world),
            [
                (3, Verdict::Failed),
                (2, Verdict::Unproven),
                (1, Verdict::Proven)
            ]
        );

        world.apply(Change::Tree {
            cwd: "C:/work".into(),
            hash: "b".into(),
        });
        assert_eq!(order(&world)[2], (1, Verdict::Outdated));
    }

    #[test]
    fn a_worker_belongs_to_the_step_it_was_launched_in() {
        let mut world = World::default();
        let step = |key: &str, state, started_at, ended_at| Step {
            key: key.into(),
            text: key.into(),
            state,
            started_at,
            ended_at,
        };
        world.apply(Change::Plan {
            agent_id: 1,
            steps: vec![
                step("a", StepState::Done, Some(10), Some(20)),
                step("b", StepState::Doing, Some(20), None),
                step("c", StepState::Todo, None, None),
            ],
        });
        let worker = |started_at| Agent {
            parent_id: Some(1),
            started_at,
            ..agent(2)
        };
        let served = |at| world.step_served(&worker(at));
        assert_eq!(
            (served(5), served(15), served(30)),
            (None, Some(0), Some(1))
        );
        assert_eq!(world.current_step(1).map(|(i, _)| i), Some(1));
    }

    #[test]
    fn events_stay_in_time_order_and_updates_replace() {
        let mut world = World::default();
        let event = |id, at, duration_ms| Event {
            id,
            agent_id: 1,
            at,
            duration_ms,
            kind: EventKind::Run,
            tool: String::new(),
            path: None,
            summary: String::new(),
        };
        for e in [
            event(1, 10, 0),
            event(2, 30, 0),
            event(3, 20, 0),
            event(1, 10, 5),
        ] {
            world.apply(Change::Event(e));
        }
        let seen: Vec<_> = world
            .events(1)
            .iter()
            .map(|e| (e.id, e.duration_ms))
            .collect();
        assert_eq!(seen, [(1, 5), (3, 0), (2, 0)]);
    }

    #[test]
    fn an_answered_question_does_not_wait_for_review() {
        let mut world = World::default();
        world.apply(Change::Agent(agent(1)));
        world.apply(Change::Task(task(5, 1)));
        assert!(world.review_queue().is_empty());
        world.apply(Change::Event(Event {
            id: 9,
            agent_id: 1,
            at: 5,
            duration_ms: 1,
            kind: EventKind::Edit,
            tool: "Edit".into(),
            path: None,
            summary: String::new(),
        }));
        let queue = world.review_queue();
        assert_eq!((queue.len(), queue[0].1), (1, Verdict::Unproven));
    }

    #[test]
    fn a_question_disappears_when_the_agent_goes_on() {
        let mut world = World::default();
        world.apply(Change::Agent(agent(1)));
        world.apply(Change::AgentState {
            agent_id: 1,
            state: AgentState::NeedsYou,
            at: 5,
        });
        world.apply(Change::Waiting {
            agent_id: 1,
            question: Some("Run it?".into()),
        });
        assert_eq!(world.question(1), Some("Run it?"));
        world.apply(Change::AgentState {
            agent_id: 1,
            state: AgentState::Working,
            at: 6,
        });
        assert_eq!(world.question(1), None);
    }

    #[test]
    fn ids_are_unique_and_ordered() {
        let ids: Vec<_> = (0..1000).map(|_| new_id()).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_result_stays_until_accepted_and_hides_while_more_is_done() {
        let mut world = World::default();
        world.apply(Change::Agent(agent(1)));
        world.apply(Change::Task(task(2, 1)));
        let question = Some(Choice {
            text: "Which one?".into(),
            ..Choice::default()
        });
        let mut report = Report {
            task_id: 2,
            question,
            ..Report::default()
        };
        world.apply(Change::Report(report.clone()));
        assert!(world.decision(1).is_some());

        // A short exchange afterwards, and then more work.
        world.apply(Change::Task(task(3, 1)));
        assert_eq!(world.result(1).map(|t| t.id), Some(2));
        let mut more = task(4, 1);
        more.finished_at = None;
        world.apply(Change::Task(more.clone()));
        assert!(world.result(1).is_none());
        more.finished_at = Some(5);
        world.apply(Change::Task(more));

        report.question.as_mut().unwrap().answer = Some("This".into());
        world.apply(Change::Report(report));
        assert!(world.decision(1).is_none() && world.result(1).is_some());
        let mut accepted = task(2, 1);
        accepted.reviewed_at = Some(6);
        world.apply(Change::Task(accepted));
        assert!(world.result(1).is_none());
    }

    #[test]
    fn a_page_that_only_opened_proves_nothing_and_takes_nothing_away() {
        let mut world = World::default();
        world.apply(Change::Agent(agent(1)));
        world.apply(Change::Task(task(2, 1)));
        world.apply(Change::Claim(Claim {
            id: 5,
            task_id: 2,
            text: "How the page looks".into(),
            source: ClaimSource::Alibi,
        }));
        world.apply(Change::Evidence(Evidence {
            id: 6,
            claim_id: 5,
            kind: EvidenceKind::Recording,
            level: Level::Observed,
            passed: true,
            tree_hash: String::new(),
            summary: String::new(),
            subject: String::new(),
            blob: None,
            created_at: 3,
        }));
        assert!(world.is_look(5));
        assert_eq!(world.verdict(&world.tasks[&2]), Verdict::Unproven);
        proof(&mut world, 2, true, "");
        assert_eq!(world.verdict(&world.tasks[&2]), Verdict::Proven);
    }
}
