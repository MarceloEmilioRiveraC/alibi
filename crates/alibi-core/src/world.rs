//! Everything on screen comes from here. The simulator, the saved history and the live agents
//! all speak through `Change`, so the window never knows which one it is showing.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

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
    /// Everything an agent did before Alibi was opened, oldest first.
    Past {
        agent_id: Id,
        events: Vec<Event>,
    },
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
    known: Known,
}

/// What takes a look at everything to know. It is worked out when somebody asks, and stays until
/// a change that can make it different.
#[derive(Default)]
struct Known {
    queue: OnceCell<Vec<(Id, Verdict)>>,
    results: OnceCell<HashMap<Id, Id>>,
    standings: OnceCell<Rc<HashMap<Id, Standing>>>,
    families: OnceCell<Rc<BTreeMap<Id, Vec<Id>>>>,
    children: OnceCell<HashMap<Option<Id>, Vec<Id>>>,
}

impl Known {
    fn forget_after(&mut self, change: &Change) {
        match change {
            Change::Agent(_) => *self = Self::default(),
            Change::AgentState { .. } => self.standings = OnceCell::new(),
            // Only an edit can turn an answer into something to review.
            Change::Event(e) if e.kind != EventKind::Edit => {}
            Change::Task(_)
            | Change::Report(_)
            | Change::Claim(_)
            | Change::Evidence(_)
            | Change::Tree { .. }
            | Change::Event(_)
            | Change::Past { .. } => {
                self.queue = OnceCell::new();
                self.results = OnceCell::new();
                self.standings = OnceCell::new();
            }
            Change::Project(_)
            | Change::Waiting { .. }
            | Change::Plan { .. }
            | Change::Server(_)
            | Change::Usage { .. } => {}
        }
    }
}

impl World {
    pub fn apply(&mut self, change: Change) {
        self.known.forget_after(&change);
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
                    Some(at) => {
                        let known = &mut events[first + at];
                        if known.kind == EventKind::Edit {
                            self.known.forget_after(&Change::Event(known.clone()));
                        }
                        *known = e;
                    }
                    None => events.insert(after, e),
                }
            }
            Change::Past { agent_id, events } => {
                self.events.insert(agent_id, events);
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
        let results = self.known.results.get_or_init(|| {
            // Of each agent, whether its result is still to be found.
            let mut open: HashMap<Id, bool> = HashMap::new();
            let mut results = HashMap::new();
            for task in self.tasks.values().rev() {
                // While it works on something else, the last result is not where it stands.
                let first = task.finished_at.is_some();
                let open = open.entry(task.agent_id).or_insert(first);
                *open &= task.reviewed_at.is_none();
                // A short exchange after the work does not hide it.
                if *open && self.is_work(task) {
                    results.insert(task.agent_id, task.id);
                    *open = false;
                }
            }
            results
        });
        self.tasks.get(results.get(&agent)?)
    }

    /// Whether it made something the user can look at, and is not only an answer.
    fn is_work(&self, task: &Task) -> bool {
        self.reports.get(&task.id).is_some_and(|r| !r.by_alibi)
            || !self.claims(task.id).is_empty()
            || self.edited(task)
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

    /// The files the agent wrote in for a task, as it called them.
    pub fn edited_files(&self, task: &Task) -> Vec<String> {
        let edits = self.task_events(task).iter();
        let edits = edits.filter(|e| e.kind == EventKind::Edit);
        edits
            .filter_map(|e| Some(e.path.as_deref()?.to_string()))
            .collect()
    }

    /// Finished work that made a claim or changed files, and that you have not reviewed. The most
    /// urgent first, then the oldest.
    pub fn review_queue(&self) -> Vec<(&Task, Verdict)> {
        let queue = self.known.queue.get_or_init(|| self.sort_queue()).iter();
        queue
            .filter_map(|(id, verdict)| Some((self.tasks.get(id)?, *verdict)))
            .collect()
    }

    fn sort_queue(&self) -> Vec<(Id, Verdict)> {
        let mut queue: Vec<_> = self
            .tasks
            .values()
            .filter(|t| t.finished_at.is_some() && t.reviewed_at.is_none())
            .filter(|t| self.is_work(t))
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
        queue.into_iter().map(|(t, v)| (t.id, v)).collect()
    }

    pub fn standings(&self) -> Rc<HashMap<Id, Standing>> {
        let known = &self.known.standings;
        known
            .get_or_init(|| self.work_out_standings().into())
            .clone()
    }

    /// Every session with all the agents under it, at any depth.
    pub fn families(&self) -> Rc<BTreeMap<Id, Vec<Id>>> {
        let known = &self.known.families;
        known
            .get_or_init(|| self.work_out_families().into())
            .clone()
    }

    /// Agents that wait for an answer, the longest wait first.
    pub fn needs_you(&self) -> Vec<&Agent> {
        self.agents
            .values()
            .filter(|a| a.state == AgentState::NeedsYou)
            .collect()
    }

    pub fn children(&self, parent: Option<Id>) -> impl Iterator<Item = &Agent> {
        let children = self.known.children.get_or_init(|| {
            let mut children: HashMap<Option<Id>, Vec<Id>> = HashMap::new();
            for agent in self.agents.values() {
                children.entry(agent.parent_id).or_default().push(agent.id);
            }
            children
        });
        let own = children.get(&parent).into_iter().flatten();
        own.filter_map(|id| self.agents.get(id))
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
    let notes = path.contains("/.claude/") && !path.contains("/.claude/worktrees/"); // a name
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
            outcome: None,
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
            tool: "".into(),
            path: None,
            summary: "".into(),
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
            summary: "".into(),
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

    /// Whatever arrives and in whatever order, what is remembered is what a new look would say.
    #[test]
    fn what_is_remembered_is_never_old() {
        let mut world = World::default();
        let mut all = Vec::new();
        let mut seed = 7_u64;
        let mut below = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let states = AgentState::ALL;
        for step in 0..1_500 {
            let id = 1 + below(6) as Id;
            let work = 100 + below(12) as Id;
            let change = match below(9) {
                0 => Change::Agent(Agent {
                    parent_id: (id > 2).then_some(1 + id % 2),
                    state: states[below(states.len() as u64) as usize],
                    ..agent(id)
                }),
                1 => Change::AgentState {
                    agent_id: id,
                    state: states[below(states.len() as u64) as usize],
                    at: step,
                },
                2 | 3 => Change::Task(Task {
                    finished_at: (below(4) > 0).then_some(work + below(30) as Id),
                    reviewed_at: (below(3) == 0).then_some(step),
                    outcome: None,
                    ..task(work, 1 + work % 6)
                }),
                4 => Change::Claim(Claim {
                    id: work * 10,
                    task_id: work,
                    text: String::new(),
                    source: ClaimSource::Agent,
                }),
                5 => Change::Tree {
                    cwd: "C:/work".into(),
                    hash: format!("{}", below(2)),
                },
                6 => Change::Evidence(Evidence {
                    id: work * 100,
                    claim_id: work * 10,
                    kind: EvidenceKind::Command,
                    level: Level::Observed,
                    passed: below(2) == 0,
                    tree_hash: format!("{}", below(2)),
                    summary: String::new(),
                    subject: "test".into(),
                    blob: None,
                    created_at: 1,
                }),
                7 => Change::Report(Report {
                    task_id: work,
                    by_alibi: below(2) == 0,
                    ..Report::default()
                }),
                _ => Change::Event(Event {
                    id: step + 10_000,
                    agent_id: id,
                    at: work + below(30) as Id,
                    duration_ms: 1,
                    kind: [EventKind::Edit, EventKind::Read][below(2) as usize],
                    tool: "".into(),
                    path: None,
                    summary: "".into(),
                }),
            };
            all.push(change.clone());
            world.apply(change);
            let mut new = World::default();
            // Nobody asks it anything until the end, so it remembers nothing.
            all.iter().cloned().for_each(|c| new.apply(c));
            let queue = |w: &World| -> Vec<_> {
                w.review_queue().iter().map(|(t, v)| (t.id, *v)).collect()
            };
            let family = |w: &World, id| w.children(id).map(|a| a.id).collect::<Vec<_>>();
            assert_eq!(queue(&world), queue(&new), "{:?}", all.last());
            assert_eq!(world.standings(), new.standings(), "{:?}", all.last());
            assert_eq!(world.families(), new.families());
            for id in 0..7 {
                let id = (id > 0).then_some(id);
                assert_eq!(family(&world, id), family(&new, id));
                let result = |w: &World| w.result(id.unwrap_or(0)).map(|t| t.id);
                assert_eq!(result(&world), result(&new), "{:?}", all.last());
            }
        }
    }
}
