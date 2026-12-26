//! The local address Claude Code's hooks report to. It answers at once, except when an agent
//! says it finished and the user asked Alibi to require proof.

use std::io::Read;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use serde_json::{Value, json};
use tiny_http::{Method, Request, Response, Server};

const MAX_BODY: u64 = 8 * 1024 * 1024;

/// Decides whether an agent that says it finished may stop. A reason sends it back to work.
/// It must answer within four seconds.
pub type Gate = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;

pub struct Receiver {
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
        std::thread::spawn(move || {
            for request in accept.incoming_requests() {
                let (sender, path, gate) = (sender.clone(), path.clone(), gate.clone());
                std::thread::spawn(move || handle(request, &path, &sender, &gate));
            }
        });
        Ok(Self {
            server,
            url,
            events,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The JSON bodies, in the order they arrived.
    pub fn events(&self) -> &mpsc::Receiver<Value> {
        &self.events
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn handle(mut request: Request, path: &str, sender: &Sender<Value>, gate: &Gate) {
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
        Some("PreToolUse" | "Stop" | "SubagentStop")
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
    // Queued before the agent goes on, so the next event cannot overtake this one.
    if value.is_object() {
        let _ = sender.send(value);
    }
    let _ = request.respond(Response::from_string(answer));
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
