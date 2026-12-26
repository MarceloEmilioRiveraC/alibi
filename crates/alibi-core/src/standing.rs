//! How each agent stands towards the user, and which of a family matters most.

use std::collections::{BTreeMap, HashMap};

use crate::*;

/// The most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    /// It stopped in the middle for an answer.
    Asks,
    /// It finished and left a decision.
    Decides,
    /// It broke, or a check of its work did.
    Failed,
    Unproven,
    Outdated,
    /// Finished and proven, and nobody has accepted it yet.
    Proven,
    Working,
    Quiet,
}

impl Standing {
    /// Something waits for the user, now or when they get to it.
    pub fn is_pending(self) -> bool {
        self <= Self::Proven
    }

    pub fn waits(self) -> bool {
        self <= Self::Decides
    }
}

impl World {
    pub fn standings(&self) -> HashMap<Id, Standing> {
        let mut results: HashMap<Id, Verdict> = HashMap::new();
        // The queue goes from the most urgent to the least, so the first one stays.
        for (task, verdict) in self.review_queue() {
            results.entry(task.agent_id).or_insert(verdict);
        }
        let standing = |a: &Agent| match (a.state, results.get(&a.id)) {
            (AgentState::NeedsYou, _) => Standing::Asks,
            // What it does now comes before what it left behind.
            (AgentState::Working | AgentState::Starting, _) => Standing::Working,
            (_, Some(_)) if self.decision(a.id).is_some() => Standing::Decides,
            (_, Some(Verdict::Failed)) => Standing::Failed,
            (_, Some(Verdict::Unproven)) => Standing::Unproven,
            (_, Some(Verdict::Outdated)) => Standing::Outdated,
            (_, Some(Verdict::Proven)) => Standing::Proven,
            // Once its lead is gone, nobody is waiting for it any more.
            (AgentState::Failed, None) if self.lead(a.id).is_some_and(|l| l.state.is_live()) => {
                Standing::Failed
            }
            _ => Standing::Quiet,
        };
        let all = self.agents.values();
        all.map(|a| (a.id, standing(a))).collect()
    }

    /// The agent at the top of the ones that launched it, which can be itself.
    pub fn lead(&self, agent: Id) -> Option<&Agent> {
        let mut at = self.agents.get(&agent)?;
        while let Some(boss) = at.parent_id.and_then(|id| self.agents.get(&id)) {
            at = boss;
        }
        Some(at)
    }

    /// Every session with all the agents under it, at any depth.
    pub fn families(&self) -> BTreeMap<Id, Vec<Id>> {
        let mut families: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
        for id in self.agents.keys() {
            let Some(lead) = self.lead(*id) else { continue };
            let family = families.entry(lead.id).or_default();
            if lead.id != *id {
                family.push(*id);
            }
        }
        families
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: Id, parent_id: Option<Id>, state: AgentState) -> Change {
        Change::Agent(Agent {
            id,
            project_id: 1,
            parent_id,
            name: String::new(),
            kind: "codex".into(),
            model: String::new(),
            is_local: false,
            cwd: "C:/work".into(),
            state,
            external_id: None,
            started_at: 0,
            ended_at: None,
        })
    }

    #[test]
    fn what_an_agent_left_shows_when_it_stops_and_a_break_only_while_its_lead_is_here() {
        let mut world = World::default();
        world.apply(agent(1, None, AgentState::Working));
        world.apply(agent(2, Some(1), AgentState::Done));
        world.apply(agent(3, Some(2), AgentState::Failed));
        world.apply(agent(4, None, AgentState::Closed));
        for (id, agent_id) in [(10, 1), (20, 2)] {
            world.apply(Change::Task(Task {
                id,
                agent_id,
                title: String::new(),
                created_at: 1,
                finished_at: Some(2),
                reviewed_at: None,
            }));
            world.apply(Change::Claim(Claim {
                id: id + 1,
                task_id: id,
                text: "It works".into(),
                source: ClaimSource::Agent,
            }));
        }
        let standings = world.standings();
        assert_eq!(standings[&1], Standing::Working);
        assert_eq!(standings[&2], Standing::Unproven);
        assert_eq!(standings[&3], Standing::Failed);
        assert_eq!(standings[&4], Standing::Quiet);
        assert_eq!(world.families()[&1], [2, 3]);
        assert!(world.families()[&4].is_empty());

        world.apply(agent(1, None, AgentState::Closed));
        assert_eq!(world.standings()[&1], Standing::Unproven);
        assert_eq!(world.standings()[&3], Standing::Quiet);
    }
}
