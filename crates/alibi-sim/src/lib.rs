//! A made-up project with as many agents as you want. Powers the demo, the pictures in the
//! README and the load tests. It never touches a real folder or a real agent.

use alibi_core::*;

/// The first one is where most of it happens.
const PROJECTS: [(&str, &str); 3] = [
    ("storefront", r"C:\work\storefront"),
    ("mobile app", r"C:\work\mobile-app"),
    ("handbook", r"C:\work\handbook"),
];
const MINUTE: i64 = 60_000;

const CART_BEFORE: &[u8] = include_bytes!("../assets/cart-before.png");
const CART_AFTER: &[u8] = include_bytes!("../assets/cart-after.png");
/// Made with the `film` example of `alibi-evidence`.
const CART_FILM: &[u8] = include_bytes!("../assets/cart.film");

/// Content behind the evidence of the demo.
pub fn blob(key: &str) -> Option<Vec<u8>> {
    let text = match key {
        "cart-before" => return Some(CART_BEFORE.to_vec()),
        "cart-after" => return Some(CART_AFTER.to_vec()),
        "cart-film" => return Some(CART_FILM.to_vec()),
        "test-cart" => TEST_CART,
        "diff-cart" => DIFF_CART,
        "test-login" => TEST_LOGIN,
        "audit-rows" => AUDIT_ROWS,
        "test-coupon" => TEST_COUPON,
        "lint" => LINT,
        "diff-generic" => DIFF_GENERIC,
        "build" => BUILD,
        _ => return None,
    };
    Some(text.trim_start().as_bytes().to_vec())
}

/// What a finished task of the demo changed.
pub fn diff(title: &str) -> &'static str {
    match title {
        "Fix the cart total" | "Shop front polish" => DIFF_CART,
        "Remove the old address form" => DIFF_GENERIC,
        "Record every login" => DIFF_LOGIN,
        "Make search twice as fast" => DIFF_SEARCH,
        "Reject expired coupons" => DIFF_COUPON,
        "Sort orders by date" => DIFF_ORDERS,
        _ => "",
    }
    .trim_start()
}

fn files_of(title: &str) -> Vec<&'static str> {
    let names = diff(title)
        .lines()
        .filter_map(|l| l.strip_prefix("diff --git a/"));
    names.filter_map(|l| l.split(" b/").next()).collect()
}

fn in_project(agent: Agent, project: usize) -> Agent {
    Agent {
        project_id: project as Id + 1,
        cwd: PROJECTS[project].1.into(),
        ..agent
    }
}

pub struct Simulator {
    random: u64,
    agents: Vec<Agent>,
    open: Vec<Option<(Task, Event)>>,
    revision: u32,
    turn: usize,
}

struct Proof {
    claim: &'static str,
    source: ClaimSource,
    /// kind, level, passed, current, subject, summary, blob
    checks: &'static [(
        EvidenceKind,
        Level,
        bool,
        bool,
        &'static str,
        &'static str,
        &'static str,
    )],
}

use ClaimSource as S;
use EvidenceKind as K;
use Level as L;

const NOTHING: &[(K, L, bool, bool, &str, &str, &str)] = &[];

#[rustfmt::skip]
const FINISHED: &[(&str, &[Proof])] = &[
    ("Fix the cart total", &[
        Proof { claim: "All tests pass", source: S::Agent, checks: &[(K::Command, L::Rerun, true, true, "npm test", "npm test: 42 passed", "test-cart")] },
        Proof { claim: "The total includes tax", source: S::Agent, checks: &[
            (K::Screenshot, L::Observed, true, false, "cart page", "Cart page before the change", "cart-before"),
            (K::Screenshot, L::Observed, true, true, "cart page", "Cart page shows $113.00 with tax", "cart-after")] },
        Proof { claim: "A purchase goes through with tax", source: S::Agent, checks: &[(K::Recording, L::Observed, true, true, "A purchase goes through with tax", "7 steps, and all of them worked", "cart-film")] },
        Proof { claim: "Only the cart changed", source: S::Alibi, checks: &[(K::Files, L::Observed, true, true, "files", "2 files changed, 8 added, 2 removed", "diff-cart")] },
    ]),
    ("Record every login", &[
        Proof { claim: "All tests pass", source: S::Agent, checks: &[(K::Command, L::Observed, true, false, "pytest tests/auth", "pytest: 18 passed", "test-login")] },
        Proof { claim: "Each login leaves a row in the audit table", source: S::User, checks: &[(K::Command, L::Observed, true, true, "python tools/audit.py --last 3", "3 rows, one per login", "audit-rows")] },
    ]),
    ("Make search twice as fast", &[
        Proof { claim: "Search is twice as fast", source: S::Agent, checks: &[(K::Note, L::Claimed, true, true, "note", "The new index should cut the time in half", "")] },
        Proof { claim: "All tests pass", source: S::Agent, checks: NOTHING },
    ]),
    ("Reject expired coupons", &[
        Proof { claim: "All tests pass", source: S::Agent, checks: &[(K::Command, L::Rerun, false, true, "npm test -- coupons", "npm test: 11 passed, 1 failed", "test-coupon")] },
        Proof { claim: "The coupon service answers", source: S::Alibi, checks: &[(K::Server, L::Observed, true, true, "localhost:8000/coupons", "200 in 14 ms", "")] },
    ]),
    ("Remove the old address form", &[
        Proof { claim: "Lint is clean", source: S::Alibi, checks: &[(K::Command, L::Observed, true, true, "npm run lint", "eslint: no problems", "lint")] },
        Proof { claim: "Nothing else used the form", source: S::Agent, checks: &[(K::Files, L::Observed, true, true, "files", "1 file deleted, nothing imports it", "diff-generic")] },
    ]),
    ("Sort orders by date", &[
        Proof { claim: "The build works", source: S::Alibi, checks: &[(K::Command, L::Observed, true, true, "npm run build", "vite: built in 2.31 s", "build")] },
    ]),
];

/// The lead of the demo that has finished.
const POLISHED: &[Proof] = &[
    Proof {
        claim: "The new shop front works from end to end",
        source: S::Agent,
        checks: &[(
            K::Recording,
            L::Observed,
            true,
            true,
            "The new shop front works from end to end",
            "7 steps, and all of them worked",
            "cart-film",
        )],
    },
    Proof {
        claim: "All tests pass",
        source: S::Agent,
        checks: &[(
            K::Command,
            L::Observed,
            true,
            true,
            "npm test",
            "npm test: 42 passed",
            "test-cart",
        )],
    },
];

/// What each finished task left for the user.
fn report(task: &Task) -> Option<Report> {
    let list = |points: &[&str]| points.iter().map(|p| p.to_string()).collect();
    let answer = |label: &str, why: &str| Answer {
        label: label.into(),
        why: why.into(),
    };
    let base = Report {
        task_id: task.id,
        ..Default::default()
    };
    Some(match task.title.as_str() {
        "Shop front polish" => Report {
            done: list(&[
                "The cart shows the tax as soon as you type the province",
                "Every price lines up, also on a narrow window",
                "The payment button says when the order is placed",
            ]),
            yours: list(&["Send the final photos of the bottles"]),
            missing: list(&["Not tried with a screen reader"]),
            question: Some(Choice {
                text: "Which photos go on the front page?".into(),
                options: vec![
                    answer(
                        "The new ones",
                        "They match the colours. Two products have none yet.",
                    ),
                    answer(
                        "The old ones",
                        "All products have one. They look dated next to the rest.",
                    ),
                ],
                pick: 0,
                answer: None,
            }),
            ..base
        },
        "Fix the cart total" => Report {
            done: list(&[
                "The total adds the tax of the province",
                "Each line is rounded before adding",
            ]),
            missing: list(&["Provinces with two taxes were not tried"]),
            ..base
        },
        "Record every login" => Report {
            done: list(&["Each login leaves a row with the time and the place"]),
            by_alibi: true,
            ..base
        },
        _ => return None,
    })
}

/// The plan of each lead, with the minutes each step took. The first one without a time is
/// the one under way.
#[rustfmt::skip]
const PLANS: &[&[(&str, i64)]] = &[
    &[("Read how checkout works today", 3), ("Agree on the new totals", 2), ("Move each piece to its own worker", 0), ("Put the pieces together", 0), ("Try a whole purchase", 0), ("Write down what changed", 0)],
    &[("List every way to sign in", 4), ("Close the weak ones", 0), ("Attack it on purpose", 0), ("Tell people what changed", 0)],
    &[("Collect what looks wrong", 60), ("Fix the small things", 190), ("Compare before and after", 80)],
    &[("Find what needs the network", 5), ("Keep a copy on the phone", 9), ("Queue what is sent", 6), ("Send it when it is back", 0), ("Try it on a train", 0)],
    &[("Draw them again for dark", 90), ("Look at them all together", 60)],
    &[("Follow the old page step by step", 90), ("Write the new one", 80)],
];

const WORKER_PLAN: &[&str] = &[
    "Read the code around it",
    "Write a test that fails",
    "Make the change",
    "Run every check",
];

const TITLES: &[&str] = &[
    "Round prices to cents",
    "Show stock on the product page",
    "Limit password attempts",
    "Send the receipt by email",
    "Split the order table",
    "Add keyboard focus to menus",
    "Cache product images",
    "Validate postal codes",
    "Translate the error messages",
    "Remove unused styles",
    "Add a health check",
    "Group taxes by province",
    "Retry failed payments",
    "Test the refund flow",
    "Document the orders API",
    "Show the delivery date",
    "Keep the cart after signing in",
    "Compress the product photos",
    "Log slow queries",
    "Check stock before paying",
    "Sort reviews by date",
];

const QUESTIONS: &[&str] = &[
    "Run: npx prisma migrate dev?",
    "Two coupons at once: add them up, or keep the larger one?",
    "Delete 14 unused images from public/?",
];

impl Simulator {
    pub fn new(seed: u64) -> Self {
        Self {
            random: seed | 1,
            agents: Vec::new(),
            open: Vec::new(),
            revision: 1,
            turn: 0,
        }
    }

    fn below(&mut self, limit: usize) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random % limit as u64) as usize
    }

    fn tree(&self) -> String {
        format!("revision-{}", self.revision)
    }

    /// Everything that happened before the window opened.
    pub fn history(&mut self, count: usize, now: Millis) -> Vec<Change> {
        let start = now - 42 * MINUTE;
        // What is over: a reviewed session of this morning, and one of two days ago.
        let morning = now - 95 * MINUTE;
        let before = now - 2 * 24 * 60 * MINUTE;
        let leads = [
            ("Checkout rewrite", "claude", "Opus 5.6", 0, start),
            ("Login hardening", "codex-cli", "GPT", 0, start),
            ("Shop front polish", "opencode", "", 0, start),
            ("Offline mode", "grok", "Grok", 1, start),
            ("Dark icons", "codex", "GPT", 1, morning),
            ("New setup page", "gemini", "Gemini", 2, before),
        ];
        let total = if count < 20 {
            count.clamp(1, 3)
        } else {
            leads.len()
        };
        let mut out = Vec::new();
        for (id, (name, path)) in (1..).zip(PROJECTS).take(if total > 3 { 3 } else { 1 }) {
            out.push(Change::Project(Project {
                id,
                path: path.into(),
                name: name.into(),
                created_at: now - 90 * MINUTE,
            }));
            out.push(Change::Tree {
                cwd: path.into(),
                hash: self.tree(),
            });
        }
        let mut parents = Vec::new();
        // The list goes from the newest to the oldest, so the first one here is the newest.
        let ids: Vec<Id> = (0..total).map(|_| new_id()).collect();
        for ((name, kind, model, project, at), id) in leads.into_iter().zip(ids.into_iter().rev()) {
            let agent = self.agent(None, name, kind, model, at);
            let agent = in_project(Agent { id, ..agent }, project);
            parents.push((agent.id, project));
            self.agents.push(agent);
        }
        for i in parents.len()..count {
            let n = i - parents.len();
            // The third lead has finished, and so has everyone who worked for it.
            let lead = match [0, 1, 0, 0, 2, 0].get(n) {
                Some(lead) => *lead,
                None => [0, 0, 1, 0, 3, 0, 1, 0][n % 8],
            };
            let (parent, project) = parents[lead % parents.len()];
            // Those that are not workers of Alibi work inside the session of their lead.
            let own = &self.agents[lead % parents.len()];
            let own = (own.kind.clone(), own.model.clone());
            let own = match own.0 == "claude" {
                true => ("claude".to_string(), "Sonnet 5.6".to_string()),
                false => own,
            };
            let (kind, model) = [
                ("codex", "qwen3.5 4b"),
                (own.0.as_str(), own.1.as_str()),
                ("codex", "devstral"),
            ][i % 3];
            // Only somebody in a terminal asks for permission.
            let asks = [FINISHED.len(), FINISHED.len() + 4].map(|n| n + parents.len());
            let (kind, model) = match asks.contains(&i) {
                true => (own.0.as_str(), own.1.as_str()),
                false => (kind, model),
            };
            let title = match i - parents.len() {
                n if n < FINISHED.len() => FINISHED[n].0,
                n => TITLES[(n - FINISHED.len()) % TITLES.len()],
            };
            let round = i.saturating_sub(parents.len() + FINISHED.len()) / TITLES.len();
            let title = match round {
                0 => title.to_string(),
                n => format!("{title}, part {}", n + 1),
            };
            let begin = start + MINUTE + self.below(9 * MINUTE as usize) as i64;
            let agent = self.agent(Some(parent), &title, kind, model, begin);
            self.agents.push(in_project(agent, project));
        }
        out.extend(self.agents.iter().cloned().map(Change::Agent));

        for index in 0..self.agents.len() {
            let agent = self.agents[index].clone();
            let nth = index.checked_sub(parents.len());
            // One lead is done, to see how a whole piece of work ends.
            let polished = index == 2 && count > 8;
            let over = nth.is_none() && index > 3;
            let finished = polished || over || nth.is_some_and(|n| n < FINISHED.len());
            let asks = nth.is_some_and(|n| n == FINISHED.len() || n == FINISHED.len() + 4);
            let end = if asks {
                now - 95_000
            } else if over {
                agent.started_at + 17 * MINUTE
            } else if polished {
                now - 5 * MINUTE
            } else if finished {
                now - (2 + nth.unwrap_or(0) as i64 * 3) * MINUTE
            } else {
                now
            };
            let task = Task {
                id: new_id(),
                agent_id: agent.id,
                title: agent.name.clone(),
                created_at: agent.started_at,
                finished_at: finished.then_some(end),
                reviewed_at: over.then_some(end),
                outcome: None,
            };
            out.push(Change::Task(task.clone()));
            out.push(self.plan(&agent, index, parents.len(), end, finished));
            let mut at = agent.started_at;
            let mut last = None;
            while at < end - 4_000 {
                let event = self.event(&agent, at, end);
                at += event.duration_ms + 800 + self.below(9_000) as i64;
                last = Some(event.clone());
                out.push(Change::Event(event));
            }
            if finished {
                let proofs = nth.map_or(POLISHED, |n| FINISHED[n].1);
                out.extend(self.proofs(&task, proofs, end));
                out.extend(report(&task).map(Change::Report));
                out.push(Change::AgentState {
                    agent_id: agent.id,
                    state: AgentState::Done,
                    at: end,
                });
                self.open.push(None);
            } else if asks {
                out.extend(self.ask(&agent, end));
                self.open.push(None);
            } else {
                self.open.push(last.map(|e| (task, e)));
            }
            if agent.parent_id.is_none() {
                let usage = Usage {
                    // One of them is almost full, to see how that looks.
                    context_percent: Some([22., 86., 56., 73., 30.][index % 5]),
                    cost_usd: Some(0.18 + 0.9 * index as f32),
                    at: Some(now),
                    ..Usage::default()
                };
                // Not every company says how much of the account is used.
                let usage = match agent.kind.as_str() {
                    "claude" => Usage {
                        five_hour_percent: Some(62.),
                        five_hour_resets: Some(now + 96 * MINUTE),
                        seven_day_percent: Some(31.),
                        ..usage
                    },
                    "codex-cli" => Usage {
                        five_hour_percent: Some(84.),
                        five_hour_resets: Some(now + 41 * MINUTE),
                        seven_day_percent: Some(14.),
                        seven_day_resets: Some(now + 3 * 24 * 60 * MINUTE),
                        ..usage
                    },
                    _ => usage,
                };
                out.push(Change::Usage {
                    agent_id: agent.id,
                    usage,
                });
            }
        }
        let lead = self.agents.first().map(|a| a.id);
        for (port, name, healthy, latency_ms, stopped) in [
            (5173, "Web server", true, Some(6), None),
            (8000, "API server", true, Some(14), None),
            (8025, "Mail preview", false, None, Some(now - 3 * MINUTE)),
        ] {
            out.push(Change::Server(Server {
                port,
                project_id: 1,
                agent_id: lead,
                name: name.into(),
                healthy,
                latency_ms,
                page: port == 5173,
                stopped_at: stopped,
            }));
        }
        out
    }

    /// The next moment: about four of these a second look alive.
    pub fn tick(&mut self, now: Millis) -> Vec<Change> {
        self.turn += 1;
        let mut out = Vec::new();
        let moves = (self.agents.len() / 12).max(1);
        for _ in 0..moves {
            let index = self.below(self.agents.len());
            let Some((task, mut event)) = self.open[index].take() else {
                continue;
            };
            event.duration_ms = (now - event.at).max(200);
            out.push(Change::Event(event));
            let agent = self.agents[index].clone();
            let next = self.event(&agent, now, now + MINUTE);
            let next = Event {
                duration_ms: 0,
                ..next
            };
            out.push(Change::Event(next.clone()));
            self.open[index] = Some((task, next));
        }
        out
    }

    fn agent(
        &mut self,
        parent: Option<Id>,
        name: &str,
        kind: &str,
        model: &str,
        at: Millis,
    ) -> Agent {
        Agent {
            id: new_id(),
            project_id: 1,
            parent_id: parent,
            name: name.into(),
            kind: kind.into(),
            model: model.into(),
            is_local: ["qwen3.5 4b", "devstral"].contains(&model),
            cwd: PROJECTS[0].1.into(),
            state: AgentState::Working,
            external_id: None,
            started_at: at,
            ended_at: None,
        }
    }

    fn plan(
        &mut self,
        agent: &Agent,
        index: usize,
        leads: usize,
        end: Millis,
        finished: bool,
    ) -> Change {
        let texts: Vec<(&str, i64)> = if index < leads {
            PLANS[index % PLANS.len()].to_vec()
        } else {
            let all = WORKER_PLAN.len();
            let done = if finished { all } else { self.below(all) };
            let took = ((end - agent.started_at) / MINUTE / (done as i64 + 1)).max(1);
            let time = |i| if i < done { took } else { 0 };
            let steps = WORKER_PLAN.iter().enumerate();
            steps.map(|(i, text)| (*text, time(i))).collect()
        };
        let mut at = agent.started_at;
        // Workers start one minute after their lead, inside the step that hands out the work.
        let scale = if index < leads { MINUTE / 10 } else { MINUTE };
        let mut current = true;
        let mut steps = Vec::new();
        for (key, (text, minutes)) in texts.into_iter().enumerate() {
            let (state, started_at, ended_at) = if minutes > 0 {
                let from = at;
                at += minutes * scale;
                (StepState::Done, Some(from), Some(at))
            } else if std::mem::take(&mut current) {
                (StepState::Doing, Some(at), None)
            } else {
                (StepState::Todo, None, None)
            };
            steps.push(Step {
                key: key.to_string(),
                text: text.into(),
                state,
                started_at,
                ended_at,
            });
        }
        Change::Plan {
            agent_id: agent.id,
            steps,
        }
    }

    fn ask(&mut self, agent: &Agent, at: Millis) -> Vec<Change> {
        let pick = agent.name.bytes().map(usize::from).sum::<usize>() % QUESTIONS.len();
        vec![
            Change::AgentState {
                agent_id: agent.id,
                state: AgentState::NeedsYou,
                at,
            },
            Change::Waiting {
                agent_id: agent.id,
                question: Some(QUESTIONS[pick].into()),
            },
            Change::Event(Event {
                id: new_id(),
                agent_id: agent.id,
                at,
                duration_ms: 0,
                kind: EventKind::Waiting,
                tool: "".into(),
                path: None,
                summary: QUESTIONS[pick].into(),
            }),
        ]
    }

    fn event(&mut self, agent: &Agent, at: Millis, end: Millis) -> Event {
        const FILES: &[&str] = &[
            "src/cart/total.ts",
            "src/cart/Cart.tsx",
            "src/orders/list.ts",
            "api/auth/login.py",
            "api/coupons.py",
            "src/search/index.ts",
            "tests/cart.test.ts",
            "src/styles/menu.css",
        ];
        const RUNS: &[&str] = &[
            "npm test",
            "npm run lint",
            "pytest tests/auth",
            "git diff --stat",
            "npm run build",
        ];
        let own = files_of(&agent.name);
        let changed = match own.len() {
            0 => FILES[self.below(FILES.len())],
            n => own[self.below(n)],
        };
        let file = FILES[self.below(FILES.len())];
        let run = RUNS[self.below(RUNS.len())];
        let (kind, tool, path, summary, longest) = match self.below(10) {
            0..=4 => (
                EventKind::Read,
                "Read",
                Some(file),
                format!("Read {file}"),
                6_000,
            ),
            5..=7 => (
                EventKind::Edit,
                "Edit",
                Some(changed),
                format!("Edit {changed}"),
                9_000,
            ),
            _ => (EventKind::Run, "Bash", None, run.to_string(), 48_000),
        };
        let duration = 900 + self.below(longest) as i64;
        Event {
            id: new_id(),
            agent_id: agent.id,
            at,
            duration_ms: duration.min((end - at).max(200)),
            kind,
            tool: tool.into(),
            path: path.map(Into::into),
            summary: summary.into(),
        }
    }

    fn proofs(&mut self, task: &Task, proofs: &[Proof], at: Millis) -> Vec<Change> {
        let mut out = Vec::new();
        for proof in proofs {
            let claim_id = new_id();
            out.push(Change::Claim(Claim {
                id: claim_id,
                task_id: task.id,
                text: proof.claim.into(),
                source: proof.source,
            }));
            for (nth, &(kind, level, passed, current, subject, summary, blob)) in
                proof.checks.iter().enumerate()
            {
                out.push(Change::Evidence(Evidence {
                    id: new_id(),
                    claim_id,
                    kind,
                    level,
                    passed,
                    tree_hash: if current {
                        self.tree()
                    } else {
                        "revision-0".into()
                    },
                    summary: summary.into(),
                    subject: subject.into(),
                    blob: (!blob.is_empty()).then(|| blob.to_string()),
                    created_at: at - 60_000 + nth as i64 * 20_000,
                }));
            }
        }
        out
    }
}

const TEST_CART: &str = "
> storefront@1.4.0 test
> vitest run

 ✓ src/cart/total.test.ts (9 tests) 14ms
   ✓ adds the tax of the shipping province
   ✓ rounds each line before adding
   ✓ keeps a free order at zero
 ✓ src/cart/Cart.test.tsx (12 tests) 96ms
 ✓ src/orders/list.test.ts (21 tests) 41ms

 Test Files  3 passed (3)
      Tests  42 passed (42)
   Duration  1.92s
";

const TEST_LOGIN: &str = "
============================= test session starts =============================
collected 18 items

tests/auth/test_login.py ............                                    [ 66%]
tests/auth/test_audit.py ......                                          [100%]

============================= 18 passed in 2.41s ==============================
";

const AUDIT_ROWS: &str = "
id    user            when                 result
1041  ana@example.com 2026-12-25 18:20:11  ok
1042  ana@example.com 2026-12-25 18:20:40  wrong password
1043  ben@example.com 2026-12-25 18:21:02  ok
";

const TEST_COUPON: &str = "
> vitest run coupons

 ✓ src/coupons/apply.test.ts (6 tests) 9ms
 ❯ src/coupons/expiry.test.ts (6 tests | 1 failed) 22ms
   ✓ accepts a coupon on its last day
   × rejects a coupon the day after it expires
     → expected 200 to be 410

 FAIL  src/coupons/expiry.test.ts > rejects a coupon the day after it expires
 AssertionError: expected 200 to be 410
   at src/coupons/expiry.test.ts:31:26

 Test Files  1 failed | 1 passed (2)
      Tests  1 failed | 11 passed (12)
";

const LINT: &str = "
> eslint src --max-warnings 0

No problems found in 184 files.
";

const BUILD: &str = "
> vite build

✓ 212 modules transformed.
dist/index.html                  0.61 kB │ gzip:  0.36 kB
dist/assets/index-Bx81kq.css    21.40 kB │ gzip:  5.02 kB
dist/assets/index-C9a0Zt.js    188.12 kB │ gzip: 60.77 kB
✓ built in 2.31s
";

const DIFF_CART: &str = "
diff --git a/src/cart/total.ts b/src/cart/total.ts
--- a/src/cart/total.ts
+++ b/src/cart/total.ts
@@ -8,9 +8,14 @@ export function cartTotal(cart: Cart): Money {
   const subtotal = sum(cart.lines.map(lineTotal));
-  return subtotal;
+  const tax = taxFor(cart.province, subtotal);
+  return subtotal.plus(tax);
 }

+export function taxFor(province: Province, amount: Money): Money {
+  return amount.times(RATES[province]).round();
+}
+
diff --git a/src/cart/Cart.tsx b/src/cart/Cart.tsx
--- a/src/cart/Cart.tsx
+++ b/src/cart/Cart.tsx
@@ -41,6 +41,7 @@ export function Cart({ cart }: Props) {
       <Row label=\"Subtotal\" value={cart.subtotal} />
-      <Row label=\"Total\" value={cart.subtotal} />
+      <Row label=\"Tax\" value={cart.tax} />
+      <Row label=\"Total\" value={cartTotal(cart)} />
";

const DIFF_LOGIN: &str = "
diff --git a/api/auth/login.py b/api/auth/login.py
--- a/api/auth/login.py
+++ b/api/auth/login.py
@@ -22,6 +22,7 @@ def login(form: LoginForm) -> Session:
     user = check_password(form.email, form.password)
+    audit.record('login', user.id)
     return open_session(user)
diff --git a/api/auth/audit.py b/api/auth/audit.py
new file mode 100644
--- /dev/null
+++ b/api/auth/audit.py
@@ -0,0 +1,2 @@
+def record(action: str, user_id: int) -> None:
+    db.add(AuditRow(action=action, user_id=user_id))
";

const DIFF_SEARCH: &str = "
diff --git a/src/search/index.ts b/src/search/index.ts
--- a/src/search/index.ts
+++ b/src/search/index.ts
@@ -14,5 +14,5 @@ export function search(text: string) {
   const words = split(text);
-  return products.filter((p) => matches(p, words));
+  return index.lookup(words).map((id) => byId[id]);
 }
";

const DIFF_COUPON: &str = "
diff --git a/api/coupons.py b/api/coupons.py
--- a/api/coupons.py
+++ b/api/coupons.py
@@ -31,6 +31,8 @@ def apply(code: str, cart: Cart) -> Cart:
     coupon = find(code)
+    if coupon.expires < today():
+        raise Gone('This coupon has expired')
     return cart.with_discount(coupon)
";

const DIFF_ORDERS: &str = "
diff --git a/src/orders/list.ts b/src/orders/list.ts
--- a/src/orders/list.ts
+++ b/src/orders/list.ts
@@ -9,4 +9,4 @@ export async function orders(user: User) {
   const rows = await db.orders.for(user);
-  return rows;
+  return rows.sort((a, b) => b.date - a.date);
 }
diff --git a/src/orders/list.test.ts b/src/orders/list.test.ts
--- a/src/orders/list.test.ts
+++ b/src/orders/list.test.ts
@@ -14,3 +14,3 @@ test('lists the orders of a user', async () => {
-  expect(ids(await orders(ana))).toEqual([1, 2, 3]);
+  expect(ids(await orders(ana))).toEqual([3, 2, 1]);
 });
";

const DIFF_GENERIC: &str = "
diff --git a/src/address/OldForm.tsx b/src/address/OldForm.tsx
deleted file mode 100644
--- a/src/address/OldForm.tsx
+++ /dev/null
@@ -1,4 +0,0 @@
-import { useState } from 'react';
-
-export function OldForm() {
-  const [street, setStreet] = useState('');
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_shows_every_verdict_and_state() {
        let mut world = World::default();
        let mut sim = Simulator::new(7);
        for change in sim.history(30, now()) {
            world.apply(change);
        }
        let verdicts: Vec<_> = world.review_queue().into_iter().map(|(_, v)| v).collect();
        for v in Verdict::ALL {
            assert!(verdicts.contains(v), "{v:?} is missing");
        }
        assert_eq!(world.agents.len(), 30);
        assert_eq!(world.needs_you().len(), 2);
        for (task, _) in world.review_queue() {
            for claim in world.claims(task.id) {
                for blob_key in world
                    .evidence(claim.id)
                    .iter()
                    .filter_map(|e| e.blob.as_deref())
                {
                    assert!(blob(blob_key).is_some(), "{blob_key} has no content");
                }
            }
        }
    }
}
