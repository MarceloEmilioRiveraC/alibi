//! The tools an agent uses to tell Alibi what it claims and to hand work to workers. A local
//! HTTP server with a random path, given to Claude Code with `--mcp-config`. Nothing said here
//! counts as proof.

use std::net::{Ipv4Addr, TcpListener};
use std::sync::mpsc::{self, Sender};

use alibi_core::{Answer, Block, Choice, EvidenceKind, Id, Report, What, new_id};
use alibi_evidence::{Act, redact};
use http_body_util::{BodyExt, Empty};
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, schemars, serde, tool, tool_handler, tool_router};
use serde_json::json;

/// Pass it to `Translator::declared`.
#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    Claim {
        claim_id: Id,
        text: String,
    },
    Evidence {
        claim_id: Id,
        kind: EvidenceKind,
        passed: bool,
        summary: String,
        subject: String,
    },
    /// Its `task_id` is not known here.
    Report(Report),
    /// Every step in order, and the place of the one under way. Past the end, all are done.
    Plan(Vec<String>, usize),
}

/// Which tools an agent gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Claude Code leading in its terminal. It keeps its plan by itself.
    Claude,
    /// Another program that leads.
    Lead,
    /// It works for whoever leads, and starts no workers of its own.
    Worker,
}

/// What an agent wants from Alibi or from the workers.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Spawn {
        name: String,
        task: String,
        /// With a model on this computer.
        local: bool,
        model: Option<String>,
        share_folder: bool,
    },
    Status,
    Result(Id),
    Message(Id, String),
    /// What went wrong in this project lately.
    Week,
    /// Something the user could forbid.
    Block(Block),
    /// Use these pages and film them as proof of the claim.
    Show {
        claim: String,
        steps: Vec<Act>,
    },
}

/// A question that waits for its answer. Without one, the agent hears that Alibi closed.
#[derive(Debug)]
pub struct Asked {
    pub ask: Ask,
    answer: tokio::sync::oneshot::Sender<Result<String, String>>,
}

impl Asked {
    pub fn answer(self, answer: Result<String, String>) {
        let _ = self.answer.send(answer);
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct SpawnArgs {
    /// A few words that name the work, for example "Fix the date parser".
    name: String,
    /// Everything the worker needs to know. It does not see your conversation.
    task: String,
    /// "local" for a model on this computer (Ollama or LM Studio), or "codex" for the user's
    /// Codex account.
    agent: String,
    /// The model. Leave it out for the default one.
    model: Option<String>,
    /// Work in your own folder instead of a git worktree. Use it for tasks that only read, or
    /// that need files git does not have.
    share_folder: Option<bool>,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct WorkerArgs {
    /// The id that `spawn_worker` returned.
    worker_id: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct MessageArgs {
    /// The id that `spawn_worker` returned.
    worker_id: String,
    /// What to tell it.
    message: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct BlockArgs {
    /// "command" for words of a command in their order, "file" for the name of a file that must
    /// not change, or "text" for something that must not be written in a file.
    kind: String,
    /// For example "git push --force", "migrations/" or "it.only(". A star stands for anything in
    /// commands and names of files.
    has: String,
    /// What an agent should do instead, in one line. It reads this when it is stopped.
    instead: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct ClaimArgs {
    /// One checkable statement, for example "All tests pass".
    text: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct EvidenceArgs {
    /// The id that `declare_claim` returned.
    claim_id: String,
    /// One of: command, screenshot, files, server, note.
    kind: String,
    /// Whether the check passed.
    passed: bool,
    /// One line, for example "npm test: 42 passed".
    summary: String,
    /// What was checked: the command, the file or the URL.
    subject: String,
}

#[derive(Clone)]
struct Tools {
    said: Sender<Declared>,
    asked: Sender<Asked>,
    router: ToolRouter<Self>,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct PlanArgs {
    /// Every step of the work, in order, a few words each.
    steps: Vec<String>,
    /// The number of the step you are on, the first being 1. When all are done, one more than
    /// the last.
    current: usize,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct ShowArgs {
    /// What it proves, in a few words: "The cart adds tax". The same words replace an older
    /// recording.
    claim: String,
    /// One action each, in order: "open http://localhost:3000/cart", "click Add notebook",
    /// "type ON into Province", "press Enter", "wait 2", "see Total: $113.00". Name things by
    /// the text a person reads. The first one opens a page, and at least one is a "see".
    steps: Vec<String>,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct ReportArgs {
    /// What works now that did not before. At most four short points.
    done: Vec<String>,
    /// What only the user can do. Leave it out if there is nothing.
    #[serde(default)]
    yours: Vec<String>,
    /// What is not done or was not checked. Say it plainly.
    #[serde(default)]
    missing: Vec<String>,
    /// One decision you need from the user. Leave it out if you need none.
    question: Option<String>,
    /// Two or three answers to that question.
    #[serde(default)]
    options: Vec<OptionArgs>,
    /// The label of the one you would choose.
    recommended: Option<String>,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(crate = "rmcp::serde")]
#[schemars(crate = "rmcp::schemars")]
struct OptionArgs {
    /// A few words.
    label: String,
    /// What it gives and what it costs, in one line.
    #[serde(default)]
    why: String,
}

/// What it says, without the empty points and without secrets.
fn report(args: ReportArgs) -> Result<Report, String> {
    let points = |list: Vec<String>| -> Vec<String> {
        let list = list.iter().map(|t| redact(t.trim()));
        list.filter(|t| !t.is_empty()).take(6).collect()
    };
    let options: Vec<Answer> = args
        .options
        .into_iter()
        .filter(|o| !o.label.trim().is_empty())
        .take(4)
        .map(|o| Answer {
            label: redact(o.label.trim()),
            why: redact(o.why.trim()),
        })
        .collect();
    let text = args.question.map(|q| redact(q.trim())).unwrap_or_default();
    let question = (!text.is_empty()).then(|| {
        let best = args.recommended.unwrap_or_default().trim().to_lowercase();
        let pick = options.iter().position(|o| o.label.to_lowercase() == best);
        Choice {
            text,
            options,
            pick: pick.unwrap_or(0),
            answer: None,
        }
    });
    let done = points(args.done);
    if done.is_empty() {
        return Err("done needs at least one point".into());
    }
    Ok(Report {
        task_id: 0,
        done,
        yours: points(args.yours),
        missing: points(args.missing),
        question,
        by_alibi: false,
    })
}

// Read by the agent with the list of tools.
#[tool_handler(router = self.router, name = "alibi", version = "1.0.0", instructions = "Alibi shows the user what you did, and the user reads the result, not the \
    process. When you finish work that changed files: if a web page changed, call show_work \
    while its server runs, once per flow. Then call finish_report. Keep both short and plain.")]
impl ServerHandler for Tools {}

#[tool_router]
impl Tools {
    #[tool(description = "Tell Alibi something you claim about your work. Returns the claim id.")]
    fn declare_claim(&self, Parameters(args): Parameters<ClaimArgs>) -> Result<String, String> {
        let claim_id = new_id();
        self.send(Declared::Claim {
            claim_id,
            text: args.text,
        })?;
        Ok(claim_id.to_string())
    }

    #[tool(description = "Attach evidence to a claim. Alibi shows it as unverified.")]
    fn attach_evidence(
        &self,
        Parameters(args): Parameters<EvidenceArgs>,
    ) -> Result<String, String> {
        let claim_id = args
            .claim_id
            .parse()
            .map_err(|_| "claim_id must be the id declare_claim returned".to_string())?;
        let kind = EvidenceKind::parse(&args.kind)
            .ok_or("kind must be command, screenshot, files, server or note")?;
        self.send(Declared::Evidence {
            claim_id,
            kind,
            passed: args.passed,
            summary: args.summary,
            subject: args.subject,
        })?;
        Ok("recorded as claimed".into())
    }

    #[tool(
        description = "Write down your steps so the user sees how far the work is. Call it when you start, and again each time you go on to the next step."
    )]
    fn write_plan(&self, Parameters(args): Parameters<PlanArgs>) -> Result<String, String> {
        let steps = args.steps.iter().map(|s| redact(s.trim()));
        let steps: Vec<String> = steps.filter(|s| !s.is_empty()).take(20).collect();
        if steps.is_empty() {
            return Err("steps needs at least one".into());
        }
        self.send(Declared::Plan(steps, args.current.max(1) - 1))?;
        Ok("The user sees it.".into())
    }

    #[tool(
        description = "Show the user that a page works. Alibi opens it in a hidden browser, follows your steps, films them and checks what you say must be seen. It answers how each step went. Only pages of this computer, with their server running."
    )]
    async fn show_work(&self, Parameters(args): Parameters<ShowArgs>) -> Result<String, String> {
        let mut steps = Vec::new();
        for line in args.steps.iter().flat_map(|s| s.lines()) {
            if line.trim().is_empty() {
                continue;
            }
            steps.push(Act::parse(line).ok_or_else(|| {
                format!(
                    "\"{line}\" is not a step. Start it with open, click, type, press, wait or see"
                )
            })?);
        }
        if !steps.iter().any(|s| matches!(s, Act::See(_))) {
            return Err("Add a \"see\" step with the text that shows it works".into());
        }
        let claim = redact(args.claim.trim());
        if claim.is_empty() {
            return Err("claim says what this proves".into());
        }
        self.ask(Ask::Show { claim, steps }).await
    }

    #[tool(
        description = "Leave the user a short report when you finish: what works now, what only they can do, what is missing and, if you need a decision, one question with options and your recommendation."
    )]
    fn finish_report(&self, Parameters(args): Parameters<ReportArgs>) -> Result<String, String> {
        self.send(Declared::Report(report(args)?))?;
        Ok("The user will read it.".into())
    }

    #[tool(
        description = "Hand a task to another agent that Alibi runs and shows to the user: Codex, or a model on this computer. It starts from the last commit, on a branch of its own in a new git worktree, without uncommitted changes or ignored files such as node_modules. Returns the worker's id at once; ask worker_result for the outcome."
    )]
    async fn spawn_worker(
        &self,
        Parameters(args): Parameters<SpawnArgs>,
    ) -> Result<String, String> {
        let local = match args.agent.as_str() {
            "local" => true,
            "codex" => false,
            _ => return Err("agent must be local or codex".into()),
        };
        self.ask(Ask::Spawn {
            name: args.name,
            task: args.task,
            local,
            model: args.model.filter(|m| !m.trim().is_empty()),
            share_folder: args.share_folder.unwrap_or(false),
        })
        .await
    }

    #[tool(
        description = "What went wrong with the agents of this project in the last 7 days, as Alibi saw it: work the user sent back and what they said, commands that keep failing, what the blocks stopped."
    )]
    async fn week_of_work(&self) -> Result<String, String> {
        self.ask(Ask::Week).await
    }

    #[tool(
        description = "Propose something that no agent may do any more. Alibi stops it without asking a model. The user decides, and until then it does nothing. Prefer a lint rule or a test of the project when one can catch it."
    )]
    async fn suggest_block(
        &self,
        Parameters(args): Parameters<BlockArgs>,
    ) -> Result<String, String> {
        let what = match args.kind.trim() {
            "command" => What::Command,
            "file" => What::File,
            "text" => What::Text,
            _ => return Err("kind must be command, file or text".into()),
        };
        let block = Block {
            id: new_id(),
            what,
            has: crate::visible(args.has.trim()),
            why: redact(&crate::visible(args.instead.trim())),
            on: false,
            proposed: true,
        };
        block.check()?;
        if redact(&block.has) != block.has {
            return Err("That looks like a secret. Block its name or its place".into());
        }
        self.ask(Ask::Block(block)).await
    }

    #[tool(description = "How every worker you started is doing.")]
    async fn worker_status(&self) -> Result<String, String> {
        self.ask(Ask::Status).await
    }

    #[tool(
        description = "Wait for a worker and read its report, what Alibi saw it prove and where its changes are. After 50 seconds it answers that the worker is still busy; ask again."
    )]
    async fn worker_result(
        &self,
        Parameters(args): Parameters<WorkerArgs>,
    ) -> Result<String, String> {
        self.ask(Ask::Result(worker(&args.worker_id)?)).await
    }

    #[tool(
        description = "Tell a worker something, for example what to fix. It reads it when it ends its current turn."
    )]
    async fn message_worker(
        &self,
        Parameters(args): Parameters<MessageArgs>,
    ) -> Result<String, String> {
        self.ask(Ask::Message(worker(&args.worker_id)?, args.message))
            .await
    }
}

fn worker(id: &str) -> Result<Id, String> {
    id.trim()
        .parse()
        .map_err(|_| "worker_id must be the id spawn_worker returned".into())
}

impl Tools {
    fn send(&self, declared: Declared) -> Result<(), String> {
        self.said
            .send(declared)
            .map_err(|_| "Alibi is not listening".to_string())
    }

    async fn ask(&self, ask: Ask) -> Result<String, String> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        let gone = "Alibi is not listening";
        self.asked
            .send(Asked { ask, answer })
            .map_err(|_| gone.to_string())?;
        answered.await.map_err(|_| gone.to_string())?
    }
}

/// Stops when dropped.
pub struct McpServer {
    url: String,
    calls: mpsc::Receiver<Declared>,
    asked: mpsc::Receiver<Asked>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl McpServer {
    pub fn start(role: Role) -> Result<Self, String> {
        let err = |e: std::io::Error| format!("could not start the MCP server: {e}");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(err)?;
        listener.set_nonblocking(true).map_err(err)?;
        let port = listener.local_addr().map_err(err)?.port();
        let path = format!("/mcp/{}", uuid::Uuid::new_v4().simple());
        let url = format!("http://127.0.0.1:{port}{path}");

        let (said, calls) = mpsc::channel();
        let (sender, asked) = mpsc::channel();
        let mut router = Tools::tool_router();
        if role == Role::Claude {
            router.remove_route("write_plan");
        }
        if role == Role::Worker {
            for tool in [
                "spawn_worker",
                "worker_status",
                "worker_result",
                "message_worker",
                "week_of_work",
                "suggest_block",
            ] {
                router.remove_route(tool);
            }
        }
        let tools = Tools {
            said,
            asked: sender,
            router,
        };
        // Stateless with plain JSON answers; the default also refuses non-local Host headers.
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(1024 * 1024);
        let service = StreamableHttpService::new(
            move || Ok(tools.clone()),
            NeverSessionManager::default().into(),
            config,
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(err)?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let serve = async {
                    while let Ok((stream, _)) = listener.accept().await {
                        let (service, path) = (service.clone(), path.clone());
                        let service = TowerToHyperService::new(service);
                        tokio::spawn(async move {
                            let guarded = hyper::service::service_fn(move |request| {
                                let known = hyper::Request::uri(&request).path() == path;
                                let answer =
                                    known.then(|| hyper::service::Service::call(&service, request));
                                async move {
                                    match answer {
                                        Some(answer) => answer.await,
                                        None => {
                                            let mut missing =
                                                hyper::Response::new(Empty::new().boxed());
                                            *missing.status_mut() = hyper::StatusCode::NOT_FOUND;
                                            Ok(missing)
                                        }
                                    }
                                }
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(TokioIo::new(stream), guarded)
                                .await;
                        });
                    }
                };
                tokio::select! {
                    () = serve => {}
                    _ = stopped => {}
                }
            });
        });
        Ok(Self {
            url,
            calls,
            asked,
            _stop: stop,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The content of the file to pass as `--mcp-config`.
    pub fn config_json(&self) -> String {
        json!({ "mcpServers": { "alibi": { "type": "http", "url": self.url } } }).to_string()
    }

    pub fn calls(&self) -> &mpsc::Receiver<Declared> {
        &self.calls
    }

    pub fn asked(&self) -> &mpsc::Receiver<Asked> {
        &self.asked
    }
}
