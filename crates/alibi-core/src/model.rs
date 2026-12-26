use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub type Id = i64;
/// Milliseconds since 1970, UTC.
pub type Millis = i64;

/// A new id, unique on this machine and ordered by creation.
pub fn new_id() -> Id {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let floor = now() << 20;
    let previous = LAST.try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
        Some(last.max(floor - 1) + 1)
    });
    previous.unwrap_or(floor).max(floor - 1) + 1
}

pub fn now() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

/// Declares an enum stored and sent as snake_case text.
macro_rules! text_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($(#[$vdoc])* #[serde(rename = $text)] $variant),+ }
        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub fn as_str(self) -> &'static str { match self { $(Self::$variant => $text),+ } }
            pub fn parse(text: &str) -> Option<Self> { match text { $($text => Some(Self::$variant),)+ _ => None } }
        }
    };
}

text_enum!(AgentState {
    Starting = "starting",
    Working = "working",
    NeedsYou = "needs_you",
    Done = "done",
    Failed = "failed",
    Closed = "closed",
});

impl AgentState {
    pub fn is_live(self) -> bool {
        matches!(self, Self::Starting | Self::Working | Self::NeedsYou)
    }
}

text_enum!(EventKind {
    Prompt = "prompt",
    Read = "read",
    Edit = "edit",
    Run = "run",
    Waiting = "waiting",
    Done = "done",
    Error = "error",
});

text_enum!(StepState { Todo = "pending", Doing = "in_progress", Done = "completed" });

text_enum!(ClaimSource { Agent = "agent", Alibi = "alibi", User = "user" });

text_enum!(EvidenceKind {
    Command = "command",
    Screenshot = "screenshot",
    /// Pages being used, frame by frame.
    Recording = "recording",
    Files = "files",
    Server = "server",
    /// Words from the agent. Never counts as proof.
    Note = "note",
});

text_enum!(
    /// Who checked the evidence.
    Level {
        Claimed = "claimed",
        Observed = "observed",
        Rerun = "rerun",
        Approved = "approved",
    }
);

text_enum!(Verdict {
    Failed = "failed",
    Outdated = "outdated",
    Unproven = "unproven",
    Proven = "proven",
});

text_enum!(
    /// How the user left some work: back with the agent, or accepted with that verdict.
    Outcome {
        SentBack = "sent_back",
        Failed = "failed",
        Outdated = "outdated",
        Unproven = "unproven",
        Proven = "proven",
    }
);

impl From<Verdict> for Outcome {
    fn from(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Failed => Self::Failed,
            Verdict::Outdated => Self::Outdated,
            Verdict::Unproven => Self::Unproven,
            Verdict::Proven => Self::Proven,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: Id,
    pub path: String,
    pub name: String,
    pub created_at: Millis,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub id: Id,
    pub project_id: Id,
    /// The agent that launched this one. `None` for a session the user opened.
    pub parent_id: Option<Id>,
    pub name: String,
    /// The program: `claude` or `codex`.
    pub kind: String,
    pub model: String,
    pub is_local: bool,
    pub cwd: String,
    pub state: AgentState,
    /// The id the program itself uses, to resume it or match its events.
    pub external_id: Option<String>,
    pub started_at: Millis,
    pub ended_at: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: Id,
    pub agent_id: Id,
    pub title: String,
    pub created_at: Millis,
    /// Set when the agent says it finished.
    pub finished_at: Option<Millis>,
    pub reviewed_at: Option<Millis>,
    /// `None` too when an older Alibi wrote it, which did not say.
    pub outcome: Option<Outcome>,
}

impl Task {
    pub fn accepted_at(&self) -> Option<Millis> {
        self.reviewed_at
            .filter(|_| self.outcome != Some(Outcome::SentBack))
    }

    pub fn sent_back_at(&self) -> Option<Millis> {
        self.reviewed_at
            .filter(|_| self.outcome == Some(Outcome::SentBack))
    }

    /// What Alibi said of it when the user accepted it.
    pub fn accepted_as(&self) -> Option<Verdict> {
        Verdict::parse(self.outcome?.as_str())
    }
}

/// One line of the plan an agent wrote for itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// What the agent calls it, to update it later.
    pub key: String,
    pub text: String,
    pub state: StepState,
    pub started_at: Option<Millis>,
    pub ended_at: Option<Millis>,
}

/// What is left to tell when a task ends, short enough to read among many.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub task_id: Id,
    pub done: Vec<String>,
    /// What only the user can do.
    pub yours: Vec<String>,
    /// What does not work yet, or was not checked.
    pub missing: Vec<String>,
    pub question: Option<Choice>,
    /// Put together by Alibi because the agent left none.
    pub by_alibi: bool,
}

/// A decision for the user, with what the agent would do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub text: String,
    pub options: Vec<Answer>,
    /// The place of the recommended one.
    pub pick: usize,
    /// What the user said.
    #[serde(default)]
    pub answer: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub label: String,
    /// What it gives and what it costs.
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub id: Id,
    pub task_id: Id,
    pub text: String,
    pub source: ClaimSource,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub id: Id,
    pub claim_id: Id,
    pub kind: EvidenceKind,
    pub level: Level,
    pub passed: bool,
    /// Fingerprint of the project's files when this was checked.
    pub tree_hash: String,
    /// One line: `npm test: 42 passed`.
    pub summary: String,
    /// What was checked, so a newer check replaces an older one: the command, the file or the URL.
    pub subject: String,
    /// Full output or image, stored by its hash.
    pub blob: Option<String>,
    pub created_at: Millis,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: Id,
    pub agent_id: Id,
    pub at: Millis,
    /// 0 while unknown.
    pub duration_ms: i64,
    pub kind: EventKind,
    // A history has hundreds of thousands of these, and they name the same few tools and files.
    pub tool: Arc<str>,
    pub path: Option<Arc<str>>,
    pub summary: Box<str>,
}

/// A program of the project that listens on a port.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub port: u16,
    pub project_id: Id,
    /// The agent whose process opened it, when known.
    pub agent_id: Option<Id>,
    pub name: String,
    pub healthy: bool,
    pub latency_ms: Option<u32>,
    /// It answers with something a person can look at.
    pub page: bool,
    /// Set when it stopped listening.
    pub stopped_at: Option<Millis>,
}

/// Usage of one session, as its own program reports it. Unknown values stay `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub context_percent: Option<f32>,
    pub cost_usd: Option<f32>,
    pub five_hour_percent: Option<f32>,
    pub five_hour_resets: Option<Millis>,
    pub seven_day_percent: Option<f32>,
    pub seven_day_resets: Option<Millis>,
    /// When it was said. The limits belong to the account, so the last word counts.
    pub at: Option<Millis>,
}
