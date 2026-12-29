//! The local address where the hooks of a session report. It answers at once, except when an agent
//! says it finished and the user asked Alibi to require proof, and when an agent needs a permission:
//! that one is held until the user answers. Its program says what its words mean.

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::programs::{Hear, Program, patch, plain};
use crate::servers::hung_up;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 64 * 1024 * 1024;

/// Decides whether an agent that says it finished may stop. A reason sends it back to work.
/// It must answer within four seconds.
pub type Gate = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;

/// How long a permission waits for the user before the terminal asks.
pub(crate) const HOLD: Duration = Duration::from_secs(12 * 3600);

/// How often to look whether the hook still waits.
const LOOK: Duration = Duration::from_secs(1);

/// The hooks that wait for the user, by a number that no other session uses.
type Holds = Arc<Mutex<HashMap<u64, Sender<String>>>>;

/// How often a program that writes down more than its hooks tell is looked at.
const TICK: Duration = Duration::from_secs(2);

/// How long somebody who asks for messages waits for one. Less than a program waits for an answer.
const TELL: Duration = Duration::from_secs(25);

/// Messages of the user for a program that asks for them.
#[derive(Default)]
struct Letters {
    all: Mutex<VecDeque<String>>,
    new: Condvar,
}

/// Nothing here is left half done, so somebody else's panic changes nothing.
fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What every request needs.
struct Desk {
    program: &'static dyn Program,
    hear: Mutex<Hear>,
    gate: Gate,
    holds: Holds,
    letters: Letters,
    path: String,
    port: u16,
    /// Why it was sent back the last time.
    sent: Mutex<String>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct Receiver {
    desk: Arc<Desk>,
    server: Arc<Server>,
    url: String,
    events: mpsc::Receiver<Value>,
}

impl Receiver {
    /// One per launched session: the random token in the URL tells it apart from anyone else.
    pub fn start(program: &'static dyn Program, gate: Gate) -> Result<Self, String> {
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
        let desk = Arc::new(Desk {
            program,
            hear: Mutex::new(program.listen()),
            gate,
            holds: Holds::default(),
            letters: Letters::default(),
            path,
            port,
            sent: Mutex::default(),
        });
        let (accept, own, out) = (server.clone(), desk.clone(), sender.clone());
        std::thread::spawn(move || {
            for request in accept.incoming_requests() {
                let (desk, out) = (own.clone(), out.clone());
                std::thread::spawn(move || desk.handle(request, &out));
            }
        });
        let own = Arc::downgrade(&desk);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(TICK);
                let Some(desk) = own.upgrade() else { return };
                let mut hear = lock(&desk.hear);
                for said in hear(Value::Null).into_iter().filter(Value::is_object) {
                    let _ = sender.send(said);
                }
            }
        });
        Ok(Self {
            desk,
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
        let hook = lock(&self.desk.holds).remove(&held);
        hook.is_some_and(|hook| hook.send(plain(said)).is_ok())
    }

    /// For a program that `takes_messages`.
    pub fn tell(&self, text: String) {
        lock(&self.desk.letters.all).push_back(text);
        self.desk.letters.new.notify_one();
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
        lock(&self.desk.holds).clear();
    }
}

impl Desk {
    fn handle(&self, mut request: Request, out: &Sender<Value>) {
        let refuse = |request: Request, code: u16| {
            let _ = request.respond(Response::empty(code));
        };
        let local = request
            .headers()
            .iter()
            .any(|h| h.field.equiv("Host") && is_loopback(h.value.as_str()));
        let to = request.url().strip_prefix(&self.path).map(str::to_string);
        let to = to.filter(|_| local && *request.method() == Method::Post);
        let Some(to) = to.filter(|to| matches!(to.as_str(), "" | "/line" | "/told")) else {
            return refuse(request, 404);
        };
        let mut body = Vec::new();
        let read = request
            .as_reader()
            .take(MAX_BODY + 1)
            .read_to_end(&mut body);
        if read.is_err() {
            return refuse(request, 413);
        }
        if to == "/told" {
            return self.give_a_letter(request);
        }
        let Some(mut said) = read_json(&body) else {
            // What cannot be read cannot be checked, so it does not run.
            let has = |name: &[u8]| body.windows(name.len()).any(|part| part == name);
            let runs = has(b"PreToolUse") || has(b"BeforeTool");
            let why = "Alibi could not read this step, so it was not run. Try it in smaller parts";
            let answer = runs.then(|| self.program.refuse("PreToolUse", why));
            return reply(request, answer.map_or("{}".into(), |answer| plain(&answer)));
        };
        if to == "/line" {
            // Not a hook, and it could carry the name of one.
            said = json!({ "hook_event_name": "AlibiLine", "said": said });
        }
        if !said.is_object() {
            return reply(request, "{}".into());
        }
        let heard = (lock(&self.hear))(said);
        let is = |said: &Value, name: &str| said["hook_event_name"] == name;
        // One call can change many files. It runs whole or not at all.
        let mut before = heard.iter().filter(|said| is(said, "PreToolUse"));
        let refused = before.find_map(|said| {
            let hidden = patch::hidden(said);
            let mut all = std::iter::once(said).chain(&hidden);
            all.find_map(|said| (self.gate)(said))
        });
        let mut answer = refused.map(|why| self.program.refuse("PreToolUse", &why));
        for mut said in heard {
            let name = said["hook_event_name"].as_str().unwrap_or_default();
            match name {
                // It never ran, so there is nothing to write down.
                "PreToolUse" if answer.is_some() => continue,
                // Of another session that an agent began: only what it is about to do matters.
                _ if said["alibi_aside"] == true => continue,
                // It repeats why it was sent back as if the user had written it.
                "UserPromptSubmit" if self.was_sent(&said) => continue,
                "UserPromptSubmit" | "Stop" | "SubagentStop" if said["alibi_over"] != true => {
                    if let Some(why) = (self.gate)(&said) {
                        answer = Some(self.program.refuse(name, &why));
                        *lock(&self.sent) = why.clone();
                        said = json!({
                            "hook_event_name": "AlibiReturned",
                            "agent_id": said["agent_id"],
                            "reason": why,
                        });
                    }
                }
                "PermissionRequest" => return self.hold(request, said, out),
                _ => {}
            }
            // Queued before the agent goes on, so the next event cannot overtake this one.
            if said.is_object() {
                let _ = out.send(said);
            }
        }
        reply(request, answer.map_or("{}".into(), |answer| plain(&answer)));
    }

    fn was_sent(&self, said: &Value) -> bool {
        let mut sent = lock(&self.sent);
        let same = !sent.is_empty() && said["prompt"].as_str().map(str::trim) == Some(sent.trim());
        if same {
            sent.clear();
        }
        same
    }

    fn hold(&self, request: Request, mut asked: Value, out: &Sender<Value>) {
        let held = NEXT.fetch_add(1, Ordering::Relaxed);
        let (decide, decided) = mpsc::channel();
        lock(&self.holds).insert(held, decide);
        asked["alibi_held"] = json!(held);
        let _ = out.send(asked);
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
                    let gone = peer.is_some_and(|peer| hung_up(self.port, peer));
                    silent = if gone { silent + 1 } else { 0 };
                    if silent > 1 || Instant::now() > until {
                        break None;
                    }
                }
            }
        };
        let said = said.unwrap_or_else(|| {
            lock(&self.holds).remove(&held);
            let lapsed = json!({ "hook_event_name": "AlibiLapsed", "alibi_held": held });
            let _ = out.send(lapsed);
            "{}".into()
        });
        reply(request, said);
    }

    /// Whoever asks waits here until there is one, and asks again if there is none.
    fn give_a_letter(&self, request: Request) {
        let none = |all: &mut VecDeque<String>| all.is_empty();
        let all = lock(&self.letters.all);
        let waited = self.letters.new.wait_timeout_while(all, TELL, none);
        let text = waited.unwrap_or_else(PoisonError::into_inner).0.pop_front();
        let peer = request.remote_addr().map(|a| a.port());
        if let Some(text) = &text
            && peer.is_some_and(|peer| hung_up(self.port, peer))
        {
            // It left while it waited. The next one that asks gets it.
            lock(&self.letters.all).push_front(text.clone());
            return;
        }
        reply(request, plain(&json!({ "text": text })));
    }
}

/// What a program sent. One written in JavaScript can cut a letter in two and send half of it.
fn read_json(body: &[u8]) -> Option<Value> {
    if body.len() as u64 > MAX_BODY {
        return None;
    }
    if let Ok(said) = serde_json::from_slice(body) {
        return Some(said);
    }
    let text = String::from_utf8_lossy(body);
    let code = |at: &str| u32::from_str_radix(at.strip_prefix("\\u")?.get(..4)?, 16).ok();
    let (mut whole, mut rest) = (String::with_capacity(text.len()), &*text);
    while let Some(at) = rest.find('\\') {
        whole.push_str(&rest[..at]);
        rest = &rest[at..];
        let first = code(rest);
        let half = first.is_some_and(|c| (0xd800..0xe000).contains(&c));
        let second = rest.get(6..).and_then(code);
        let pair = first.is_some_and(|c| c < 0xdc00)
            && second.is_some_and(|c| (0xdc00..0xe000).contains(&c));
        let long = match (first, half, pair) {
            (_, true, true) => 12,
            (Some(_), ..) => 6,
            _ => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
        };
        whole.push_str(if half && !pair {
            "\\ufffd"
        } else {
            &rest[..long]
        });
        rest = &rest[long..];
    }
    whole.push_str(rest);
    serde_json::from_str(&whole).ok()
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
