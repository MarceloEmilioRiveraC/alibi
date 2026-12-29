//! The local address Claude Code's hooks report to. It answers at once, except when an agent
//! says it finished and the user asked Alibi to require proof, and when an agent needs a permission:
//! that one is held until the user answers.

use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::servers::hung_up;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 8 * 1024 * 1024;

/// Decides whether an agent that says it finished may stop. A reason sends it back to work.
/// It must answer within four seconds.
pub type Gate = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;

/// How long a permission waits for the user before the terminal asks.
pub(crate) const HOLD: Duration = Duration::from_secs(12 * 3600);

/// How often to look whether the hook still waits.
const LOOK: Duration = Duration::from_secs(1);

/// The hooks that wait for the user, by a number that no other session uses.
type Holds = Arc<Mutex<HashMap<u64, Sender<String>>>>;

static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct Receiver {
    holds: Holds,
    server: Arc<Server>,
    url: String,
    events: mpsc::Receiver<Value>,
}

impl Receiver {
    /// One per launched session: the random token in the URL tells it apart from anyone else.
    pub fn start() -> Result<Self, String> {
        Self::start_with(Arc::new(|_| None))
    }

    pub fn start_with(gate: Gate) -> Result<Self, String> {
        let server = Server::http("127.0.0.1:0")
            .map_err(|e| format!("could not open a local port for hooks: {e}"))?;
        let server = Arc::new(server);
        let port = server
            .server_addr()
            .to_ip()
            .ok_or("the hook server has no port")?
            .port();
        let path = format!("/hook/{}", uuid::Uuid::new_v4().simple());
        let url = format!("http://127.0.0.1:{port}{path}");
        // Unbounded on purpose: a slow reader must not slow the agent down.
        let (sender, events) = mpsc::channel();
        let accept = server.clone();
        let holds = Holds::default();
        let waiting = holds.clone();
        std::thread::spawn(move || {
            for request in accept.incoming_requests() {
                let (sender, path, gate) = (sender.clone(), path.clone(), gate.clone());
                let holds = waiting.clone();
                std::thread::spawn(move || handle(request, &path, port, &sender, &gate, &holds));
            }
        });
        Ok(Self {
            holds,
            server,
            url,
            events,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Lets a held hook go with these words. Returns whether it was still waiting.
    pub fn answer(&self, held: u64, said: &Value) -> bool {
        let hook = self.holds.lock().ok().and_then(|mut h| h.remove(&held));
        hook.is_some_and(|hook| hook.send(said.to_string()).is_ok())
    }

    /// The JSON bodies, in the order they arrived.
    pub fn events(&self) -> &mpsc::Receiver<Value> {
        &self.events
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.server.unblock();
        // Whoever still waits is asked in the terminal.
        if let Ok(mut holds) = self.holds.lock() {
            holds.clear();
        }
    }
}

fn handle(
    mut request: Request,
    path: &str,
    port: u16,
    sender: &Sender<Value>,
    gate: &Gate,
    holds: &Holds,
) {
    let refuse = |request: Request, code: u16| {
        let _ = request.respond(Response::empty(code));
    };
    let local = request
        .headers()
        .iter()
        .any(|h| h.field.equiv("Host") && is_loopback(h.value.as_str()));
    let line = request.url().strip_prefix(path) == Some("/line");
    if !local || !(line || request.url() == path) || *request.method() != Method::Post {
        return refuse(request, 404);
    }
    if request.body_length().is_some_and(|n| n as u64 > MAX_BODY) {
        return refuse(request, 413);
    }
    let mut body = Vec::new();
    let read = request
        .as_reader()
        .take(MAX_BODY + 1)
        .read_to_end(&mut body);
    if read.is_err() || body.len() as u64 > MAX_BODY {
        return refuse(request, 413);
    }
    let mut value: Value = serde_json::from_slice(&body).unwrap_or_default();
    if line {
        // Not a hook, and it could carry the name of one.
        value = json!({ "hook_event_name": "AlibiUsage", "said": value });
    }
    let mut answer = "{}".to_string();
    if matches!(
        value["hook_event_name"].as_str(),
        Some("UserPromptSubmit" | "PreToolUse" | "Stop" | "SubagentStop")
    ) && let Some(reason) = gate(&value)
    {
        if value["hook_event_name"] == "PreToolUse" {
            answer = json!({ "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            } })
            .to_string();
            // It never ran, so there is nothing to write down.
            value = Value::Null;
        } else {
            answer = json!({ "decision": "block", "reason": reason }).to_string();
            value = json!({
                "hook_event_name": "AlibiReturned",
                "agent_id": value["agent_id"],
                "reason": reason,
            });
        }
    }
    if value["hook_event_name"] == "PermissionRequest" {
        let held = NEXT.fetch_add(1, Ordering::Relaxed);
        let (decide, decided) = mpsc::channel();
        if let Ok(mut holds) = holds.lock() {
            holds.insert(held, decide);
        }
        value["alibi_held"] = json!(held);
        let _ = sender.send(value);
        let peer = request.remote_addr().map(|a| a.port());
        let until = Instant::now() + HOLD;
        let mut silent = 0;
        let said = loop {
            match decided.recv_timeout(LOOK) {
                Ok(said) => break Some(said),
                Err(RecvTimeoutError::Disconnected) => break None,
                // Answered in the terminal, so nobody listens here any more.
                Err(RecvTimeoutError::Timeout) => {
                    // Twice, because one list of Windows can miss a row.
                    let gone = peer.is_some_and(|peer| hung_up(port, peer));
                    silent = if gone { silent + 1 } else { 0 };
                    if silent > 1 || Instant::now() > until {
                        break None;
                    }
                }
            }
        };
        let said = said.unwrap_or_else(|| {
            if let Ok(mut holds) = holds.lock() {
                holds.remove(&held);
            }
            let lapsed = json!({ "hook_event_name": "AlibiLapsed", "alibi_held": held });
            let _ = sender.send(lapsed);
            "{}".into()
        });
        return reply(request, said);
    }
    // Queued before the agent goes on, so the next event cannot overtake this one.
    if value.is_object() {
        let _ = sender.send(value);
    }
    reply(request, answer);
}

fn reply(request: Request, said: String) {
    // Claude Code reads the words of a hook as plain text without it.
    let json = Header::from_bytes("Content-Type", "application/json").ok();
    let mut response = Response::from_string(said);
    if let Some(json) = json {
        response.add_header(json);
    }
    let _ = request.respond(response);
}

/// Guards against a web page that points its own domain name at 127.0.0.1.
fn is_loopback(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.parse::<u16>().is_ok() => name,
        _ => host,
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("localhost")
        || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
