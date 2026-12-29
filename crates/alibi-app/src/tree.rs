//! Which sessions the list on the left shows, in which groups and in which order. Nothing here
//! draws, so each rule can be tested on its own.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use alibi_core::*;
use serde::{Deserialize, Serialize};

use crate::settings::Arranged;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    #[default]
    Project,
    State,
    Date,
}

impl By {
    pub const ALL: [By; 3] = [By::Project, By::State, By::Date];

    pub fn label(self) -> &'static str {
        match self {
            By::Project => "By project",
            By::State => "By state",
            By::Date => "By date",
        }
    }
}

const DAY: Millis = 86_400_000;
/// Sessions of a project where nothing goes on.
const LAST: usize = 5;
/// Agents under a session before the quiet ones become one row.
const FEW: usize = 6;

/// Every agent as it stands now.
#[derive(Default)]
pub struct Now {
    pub standings: Rc<HashMap<Id, Standing>>,
    pub families: Rc<BTreeMap<Id, Vec<Id>>>,
}

impl Now {
    pub fn of(world: &World) -> Self {
        Self {
            standings: world.standings(),
            families: world.families(),
        }
    }

    pub fn standing(&self, agent: Id) -> Standing {
        *self.standings.get(&agent).unwrap_or(&Standing::Quiet)
    }

    pub fn crew(&self, lead: Id) -> &[Id] {
        self.families.get(&lead).map_or(&[], Vec::as_slice)
    }

    /// The most urgent of a session and everyone under it.
    pub fn family(&self, lead: Id) -> Standing {
        let crew = self.crew(lead).iter().map(|id| self.standing(*id));
        crew.fold(self.standing(lead), Standing::min)
    }

    /// Whether somebody of a session works or waits for a permission, also when another one of it
    /// has something more urgent for the user.
    pub fn is_at_it(&self, lead: Id) -> bool {
        let mut all = self.crew(lead).iter().chain([&lead]);
        all.any(|id| matches!(self.standing(*id), Standing::Working | Standing::Asks))
    }

    /// What the mark of a session says, except in Timeline, where each speaks for itself. Here it
    /// speaks for everyone under it: who needs the user first, then what broke, and as long as
    /// somebody works the rest can wait.
    pub fn speaks(&self, lead: Id) -> Standing {
        let family = self.family(lead);
        let mut all = self.crew(lead).iter().chain([&lead]);
        let works = all.any(|id| self.standing(*id) == Standing::Working);
        match works && family > Standing::Failed {
            true => Standing::Working,
            false => family,
        }
    }

    /// How a session and everyone under it stand, in numbers.
    pub fn tally(&self, lead: Id) -> Vec<(Standing, usize)> {
        let all = self.crew(lead).iter().chain([&lead]);
        tally(all.map(|id| self.standing(*id)))
    }

    /// The rows under a session: who has something for the user, the most urgent first, and how
    /// many more there are and how many of those work. While looking for something, who has it.
    pub fn shown(&self, lead: Id, found: impl Fn(Id) -> bool) -> (Vec<Id>, usize, usize) {
        let mut crew = self.crew(lead).to_vec();
        crew.sort_by_key(|id| self.standing(*id));
        let all = crew.len();
        if crew.iter().any(|id| found(*id)) {
            crew.retain(|id| found(*id));
            crew.truncate(FEW);
        } else if all > FEW {
            // Proven work waits in Review, so in a big crew it is only counted.
            crew.retain(|id| self.standing(*id) < Standing::Proven);
            crew.truncate(FEW);
        }
        let rest = self.crew(lead).iter().filter(|id| !crew.contains(id));
        let busy = rest.filter(|id| self.standing(**id) == Standing::Working);
        let busy = busy.count();
        (crew.clone(), all - crew.len(), busy)
    }
}

/// How many stand each way, the most urgent first. What means the same to the user counts as one,
/// and who is quiet does not count.
pub fn tally(all: impl Iterator<Item = Standing>) -> Vec<(Standing, usize)> {
    let mut found: BTreeMap<Standing, usize> = BTreeMap::new();
    for standing in all {
        let kind = match standing {
            Standing::Quiet => continue,
            Standing::Decides => Standing::Asks,
            Standing::Outdated => Standing::Unproven,
            other => other,
        };
        *found.entry(kind).or_default() += 1;
    }
    found.into_iter().collect()
}

pub struct Group {
    pub key: String,
    pub title: String,
    pub project: Option<Id>,
    pub sessions: Vec<Id>,
    /// Older sessions that are not shown.
    pub more: usize,
    pub tally: Vec<(Standing, usize)>,
    pub standing: Standing,
}

impl Group {
    /// Nothing goes on in it, so it starts closed.
    pub fn is_quiet(&self) -> bool {
        self.standing == Standing::Quiet
    }
}

/// The start of the user's own day, in UTC.
fn midnight(now: Millis, zone_min: i64) -> Millis {
    let zone = zone_min * 60_000;
    (now + zone).div_euclid(DAY) * DAY - zone
}

pub struct Sorting<'a> {
    pub world: &'a World,
    pub now: &'a Now,
    pub arranged: &'a Arranged,
    pub open: &'a dyn Fn(Id) -> bool,
    pub at: Millis,
    pub zone_min: i64,
    /// Words of the filter, in lower case.
    pub words: &'a [String],
}

impl Sorting<'_> {
    /// Archived work comes back by itself if it still has something for the user.
    fn is_hidden(&self, lead: Id) -> bool {
        self.arranged.archived.contains(&lead)
            && !(self.open)(lead)
            && !self.now.family(lead).is_pending()
    }

    fn matches(&self, lead: &Agent) -> bool {
        let crew = self.now.crew(lead.id).iter();
        let crew = crew.filter_map(|id| self.world.agents.get(id));
        let mut text = crew.fold(lead.name.to_lowercase(), |text, a| {
            text + "\n" + &a.name.to_lowercase()
        });
        if let Some(project) = self.world.projects.get(&lead.project_id) {
            text = text + "\n" + &project.name.to_lowercase();
        }
        self.words.iter().all(|w| text.contains(w))
    }

    fn last_seen(lead: &Agent) -> Millis {
        lead.ended_at.unwrap_or(lead.started_at)
    }

    fn is_current(&self, lead: &Agent) -> bool {
        (self.open)(lead.id)
            || self.now.family(lead.id).is_pending()
            || self.arranged.pinned.contains(&lead.id)
            || Self::last_seen(lead) >= midnight(self.at, self.zone_min)
    }

    /// The groups to draw, each with its sessions: the pinned ones first, then the newest.
    pub fn groups(&self) -> Vec<Group> {
        let mut leads: Vec<&Agent> = self
            .world
            .children(None)
            .filter(|a| !self.is_hidden(a.id) && self.matches(a))
            .collect();
        leads.sort_by_key(|a| {
            (
                !self.arranged.pinned.contains(&a.id),
                std::cmp::Reverse(a.id),
            )
        });
        match self.arranged.by {
            By::Project => self.by_project(&leads),
            By::State => self.split(&leads, |a| match self.now.family(a.id) {
                Standing::Asks | Standing::Decides => Some((0, "Waiting for you")),
                s if s.is_pending() => Some((1, "To review")),
                Standing::Working => Some((2, "Working")),
                _ if self.is_current(a) => Some((3, "Quiet")),
                _ => None,
            }),
            By::Date => {
                let today = midnight(self.at, self.zone_min);
                self.split(&leads, |a| match Self::last_seen(a) {
                    _ if (self.open)(a.id) => Some((0, "Today")),
                    at if at >= today => Some((0, "Today")),
                    at if at >= today - DAY => Some((1, "Yesterday")),
                    at if at >= today - 7 * DAY => Some((2, "Last 7 days")),
                    _ => Some((3, "Before")),
                })
            }
        }
    }

    fn group(&self, key: String, title: &str, sessions: Vec<Id>, more: usize) -> Group {
        let all = sessions.iter().flat_map(|id| {
            let crew = self.now.crew(*id).iter().copied();
            crew.chain([*id])
        });
        let all: Vec<Standing> = all.map(|id| self.now.standing(id)).collect();
        Group {
            key,
            title: title.into(),
            project: None,
            sessions,
            more,
            tally: tally(all.iter().copied()),
            standing: all.into_iter().min().unwrap_or(Standing::Quiet),
        }
    }

    fn by_project(&self, leads: &[&Agent]) -> Vec<Group> {
        // Projects go by their newest session, so they do not jump around while agents work.
        let mut projects: Vec<Id> = Vec::new();
        let mut newest: Vec<&&Agent> = leads.iter().collect();
        newest.sort_by_key(|a| std::cmp::Reverse(a.id));
        for a in newest {
            if !projects.contains(&a.project_id) {
                projects.push(a.project_id);
            }
        }
        let groups = projects.into_iter().filter_map(|id| {
            let project = self.world.projects.get(&id)?;
            let own: Vec<&&Agent> = leads.iter().filter(|a| a.project_id == id).collect();
            let total = own.len();
            let current = |a: &&&Agent| self.is_current(a) || !self.words.is_empty();
            let mut shown: Vec<Id> = own.iter().copied().filter(current).map(|a| a.id).collect();
            if shown.is_empty() {
                shown = own.iter().take(LAST).map(|a| a.id).collect();
            }
            let more = total - shown.len();
            Some(Group {
                project: Some(id),
                ..self.group(format!("p {}", project.path), &project.name, shown, more)
            })
        });
        groups.collect()
    }

    fn split(
        &self,
        leads: &[&Agent],
        place: impl Fn(&Agent) -> Option<(usize, &'static str)>,
    ) -> Vec<Group> {
        let mut groups: BTreeMap<(usize, &str), Vec<Id>> = BTreeMap::new();
        for a in leads {
            if let Some(place) = place(a) {
                groups.entry(place).or_default().push(a.id);
            }
        }
        let groups = groups.into_iter().map(|((_, title), sessions)| {
            let more = sessions.len().saturating_sub(40);
            let sessions = sessions.into_iter().take(40).collect();
            self.group(format!("g {title}"), title, sessions, more)
        });
        groups.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Millis = 100 * DAY + DAY / 2;

    fn session(id: Id, project_id: Id, name: &str, days_ago: i64) -> Change {
        let at = NOW - days_ago * DAY;
        Change::Agent(Agent {
            id,
            project_id,
            parent_id: None,
            name: name.into(),
            kind: "claude".into(),
            model: String::new(),
            is_local: false,
            cwd: format!("C:/{project_id}"),
            state: AgentState::Closed,
            external_id: None,
            started_at: at,
            ended_at: Some(at),
        })
    }

    fn worker(id: Id, parent: Id, name: &str, state: AgentState) -> Change {
        let Change::Agent(a) = session(id, 1, name, 0) else {
            unreachable!()
        };
        Change::Agent(Agent {
            parent_id: Some(parent),
            state,
            ..a
        })
    }

    fn world() -> World {
        let mut world = World::default();
        for (id, name) in [(1, "shop"), (2, "handbook")] {
            world.apply(Change::Project(Project {
                id,
                path: format!("C:/{name}"),
                name: name.into(),
                created_at: 0,
            }));
        }
        world.apply(session(20, 2, "Old words", 9));
        world.apply(session(30, 1, "Older cart", 3));
        world.apply(session(40, 1, "Cart", 0));
        world.apply(session(50, 1, "Login", 0));
        world
    }

    fn list(world: &World, arranged: &Arranged, words: &[&str]) -> Vec<(String, Vec<Id>, usize)> {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let sorting = Sorting {
            world,
            now: &Now::of(world),
            arranged,
            open: &|_| false,
            at: NOW,
            zone_min: 0,
            words: &words,
        };
        let groups = sorting.groups().into_iter();
        groups.map(|g| (g.title, g.sessions, g.more)).collect()
    }

    fn row(title: &str, sessions: &[Id], more: usize) -> (String, Vec<Id>, usize) {
        (title.into(), sessions.to_vec(), more)
    }

    #[test]
    fn projects_show_what_is_current_and_count_the_rest() {
        let world = world();
        let mut arranged = Arranged::default();
        let shop = |sessions: &[Id], more| [row("shop", sessions, more), row("handbook", &[20], 0)];
        assert_eq!(list(&world, &arranged, &[]), shop(&[50, 40], 1));
        arranged.pinned.insert(30);
        assert_eq!(list(&world, &arranged, &[]), shop(&[30, 50, 40], 0));
        arranged.archived.insert(50);
        assert_eq!(list(&world, &arranged, &[]), shop(&[30, 40], 0));
        assert_eq!(
            list(&world, &arranged, &["cart"]),
            [row("shop", &[30, 40], 0)]
        );
    }

    #[test]
    fn archived_work_comes_back_when_it_has_something_for_you() {
        let mut world = world();
        let mut arranged = Arranged::default();
        arranged.archived.insert(40);
        arranged.by = By::State;
        assert_eq!(list(&world, &arranged, &[]), [row("Quiet", &[50], 0)]);
        world.apply(worker(41, 40, "Taxes", AgentState::NeedsYou));
        let asks = [row("Waiting for you", &[40], 0), row("Quiet", &[50], 0)];
        assert_eq!(list(&world, &arranged, &[]), asks);
        arranged.by = By::Date;
        let dates = [
            row("Today", &[50, 40], 0),
            row("Last 7 days", &[30], 0),
            row("Before", &[20], 0),
        ];
        assert_eq!(list(&world, &arranged, &[]), dates);
        assert_eq!(
            list(&world, &arranged, &["taxes"]),
            [row("Today", &[40], 0)]
        );
    }

    #[test]
    fn a_big_crew_shows_who_has_something_and_sums_the_rest() {
        let mut world = world();
        for id in 41..49 {
            world.apply(worker(id, 40, "", AgentState::Working));
        }
        world.apply(worker(45, 40, "", AgentState::NeedsYou));
        world.apply(worker(46, 40, "", AgentState::Done));
        let now = Now::of(&world);
        assert_eq!(now.shown(40, |_| false), (vec![45], 7, 6));
        // Looking for something, only who has it.
        let (found, rest, _) = now.shown(40, |id| id == 42 || id == 43);
        assert_eq!((found.len(), rest), (2, 6));
        assert_eq!(now.family(40), Standing::Asks);
        assert_eq!(now.family(50), Standing::Quiet);
    }

    #[test]
    fn a_session_speaks_for_everyone_under_it() {
        let mut world = world();
        world.apply(worker(41, 40, "", AgentState::Working));
        world.apply(worker(42, 40, "", AgentState::Done));
        world.apply(Change::Task(Task {
            id: 420,
            agent_id: 42,
            title: String::new(),
            created_at: 1,
            finished_at: Some(2),
            reviewed_at: None,
            outcome: None,
        }));
        world.apply(Change::Claim(Claim {
            id: 421,
            task_id: 420,
            text: "It works".into(),
            source: ClaimSource::Agent,
        }));
        let now = Now::of(&world);
        // Somebody still works, so what has no evidence can wait.
        assert_eq!(now.speaks(40), Standing::Working);
        let counts = [(Standing::Unproven, 1), (Standing::Working, 1)];
        assert_eq!(now.tally(40), counts);
        world.apply(worker(41, 40, "", AgentState::Closed));
        assert_eq!(Now::of(&world).speaks(40), Standing::Unproven);
        world.apply(worker(41, 40, "", AgentState::NeedsYou));
        assert_eq!(Now::of(&world).speaks(40), Standing::Asks);
    }

    #[test]
    fn a_session_is_at_it_while_anybody_of_it_works() {
        let mut world = world();
        world.apply(worker(41, 40, "Failed", AgentState::Failed));
        assert!(!Now::of(&world).is_at_it(40));
        world.apply(worker(42, 40, "Works", AgentState::Working));
        assert!(Now::of(&world).is_at_it(40));
    }
}
