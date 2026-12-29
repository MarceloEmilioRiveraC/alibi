//! Uses a page the way a person would and films it. The agent only writes the steps, one per
//! line and in plain words, so a small model can do it and none can make the film up.
//!
//! ```text
//! open http://localhost:5173/cart
//! click Add notebook
//! type ON into Province
//! press Enter
//! see Total: $113.00
//! wait 2
//! ```

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::quiet;
use crate::rerun::Tree;

const MOST_STEPS: usize = 25;
const MOST_FRAMES: usize = 600;
/// About sixteen pictures a second are enough to follow what happens.
const BETWEEN: u64 = 60;
/// The agent waits for the answer, and its program does not wait a minute.
const LONGEST: Duration = Duration::from_secs(40);
const VIEW: (u32, u32) = (1280, 800);
const HEADER: &[u8] = b"ALIBI-FILM-1\n";

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open(String),
    Click(String),
    Type(String, String),
    Press(String),
    See(String),
    Wait(u64),
}

impl Act {
    /// Reads one line, forgiving what small models add around it.
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        let line = line.trim_start_matches(|c: char| {
            c.is_ascii_digit() || matches!(c, '-' | '*' | '.' | ')' | '`' | ' ')
        });
        let line = line.trim_end_matches('`');
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = bare(rest);
        let word = word.trim_end_matches(':').to_lowercase();
        if rest.is_empty() {
            return None;
        }
        Some(match word.as_str() {
            "open" | "go" | "visit" => Self::Open(bare(rest.trim_start_matches("to ")).into()),
            "click" | "tap" => Self::Click(rest.trim_start_matches("on ").into()),
            "type" | "write" | "fill" => {
                let (text, place) = rest.rsplit_once(" into ").or(rest.rsplit_once(" in "))?;
                Self::Type(bare(text).into(), bare(place).into())
            }
            "press" => Self::Press(rest.into()),
            "see" | "expect" => Self::See(rest.into()),
            "wait" => {
                let number = rest.split(|c: char| !c.is_ascii_digit()).next()?;
                Self::Wait(number.parse::<u64>().ok()?.clamp(1, 10))
            }
            _ => return None,
        })
    }

    pub fn label(&self) -> String {
        match self {
            Self::Open(url) => format!("Open {url}"),
            Self::Click(what) => format!("Click {what}"),
            // What was typed is only told once its field is known not to be a password.
            Self::Type(_, place) => format!("Type into {place}"),
            Self::Press(key) => format!("Press {key}"),
            Self::See(text) => format!("See {text}"),
            Self::Wait(s) => format!("Wait {s} s"),
        }
    }
}

fn bare(text: &str) -> &str {
    let text = text.trim();
    for quote in ['"', '\'', '`', '\u{201c}'] {
        let end = if quote == '\u{201c}' {
            '\u{201d}'
        } else {
            quote
        };
        if let Some(inner) = text.strip_prefix(quote).and_then(|t| t.strip_suffix(end)) {
            return inner.trim();
        }
    }
    text
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Walked {
    pub label: String,
    /// `None` when an earlier step made it pointless.
    pub ok: Option<bool>,
    /// What went wrong, in words that help to correct the step.
    pub why: String,
    /// The frame that shows how it ended.
    pub frame: usize,
}

/// What happened, frame by frame, and how each step went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    /// JPEG pictures with the milliseconds since the start.
    pub frames: Vec<(u64, Vec<u8>)>,
    pub steps: Vec<Walked>,
    /// Errors the page itself threw.
    pub errors: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Index {
    frames: Vec<(u64, usize)>,
    steps: Vec<Walked>,
    errors: Vec<String>,
}

impl Film {
    pub fn passed(&self) -> bool {
        !self.steps.is_empty() && self.steps.iter().all(|s| s.ok == Some(true))
    }

    /// "5 steps, and all of them worked"
    pub fn summary(&self) -> String {
        let total = self.steps.len();
        let mut text = match self.steps.iter().find(|s| s.ok == Some(false)) {
            Some(bad) => return format!("{}: {}", bad.label, bad.why),
            None if total == 1 => "1 step, and it worked".to_string(),
            None => format!("{total} steps, and all of them worked"),
        };
        if !self.errors.is_empty() {
            text += ", but the page reported an error";
        }
        text
    }

    /// Step by step, for the agent that asked.
    pub fn account(&self) -> String {
        let steps = self.steps.iter().map(|s| match s.ok {
            Some(true) => format!("ok: {}", s.label),
            Some(false) => format!("FAILED: {}. {}", s.label, s.why),
            None => format!("not tried: {}", s.label),
        });
        let errors = self
            .errors
            .iter()
            .map(|e| format!("The page reported: {e}"));
        steps.chain(errors).collect::<Vec<_>>().join("\n")
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let index = Index {
            frames: self.frames.iter().map(|(at, f)| (*at, f.len())).collect(),
            steps: self.steps.clone(),
            errors: self.errors.clone(),
        };
        let index = serde_json::to_vec(&index).unwrap_or_default();
        let mut out = HEADER.to_vec();
        out.extend((index.len() as u32).to_le_bytes());
        out.extend(index);
        self.frames.iter().for_each(|(_, f)| out.extend(f));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(HEADER)?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let (index, mut rest) = rest.split_at_checked(u32::from_le_bytes(*size) as usize)?;
        let index: Index = serde_json::from_slice(index).ok()?;
        let mut frames = Vec::with_capacity(index.frames.len());
        for (at, size) in index.frames {
            let (frame, more) = rest.split_at_checked(size)?;
            frames.push((at, frame.to_vec()));
            rest = more;
        }
        Some(Self {
            frames,
            steps: index.steps,
            errors: index.errors,
        })
    }
}

/// Only pages this computer serves: an agent must not send Alibi's browser anywhere else.
pub fn is_local(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    let Some(rest) = rest else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // `http://localhost@elsewhere` is elsewhere.
    if host.contains(['@', '\\']) {
        return false;
    }
    let name = match host.strip_prefix('[') {
        Some(six) => six.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1") || name.ends_with(".localhost")
}

/// Edge comes with Windows; Chrome does as well.
fn browser() -> Option<PathBuf> {
    let bases = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"];
    let places = [
        "Microsoft/Edge/Application/msedge.exe",
        "Google/Chrome/Application/chrome.exe",
    ];
    places
        .iter()
        .flat_map(|place| {
            bases
                .iter()
                .filter_map(std::env::var_os)
                .map(move |base| PathBuf::from(base).join(place))
        })
        .find(|exe| exe.is_file())
}

/// A hidden browser with this profile, and the way to talk to it.
pub(crate) fn launch(
    profile: &Path,
    more: &[&str],
) -> Result<(Tree, WebSocket<TcpStream>), String> {
    let exe = browser().ok_or("No Edge or Chrome was found to open the page with")?;
    // The browser writes here which port it got and the path to talk to it. One from another day
    // leads nowhere.
    let note = profile.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&note);
    let mut command = quiet(exe);
    command
        .args(["--headless=new", "--remote-debugging-port=0"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--no-first-run", "--no-default-browser-check"])
        .args(["--disable-extensions", "--disable-sync", "--mute-audio"])
        .arg("--allow-insecure-localhost")
        .args(more)
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (_, tree) =
        Tree::spawn(&mut command).map_err(|e| format!("the browser did not start: {e}"))?;
    let start = Instant::now();
    let (port, path) = loop {
        let text = std::fs::read_to_string(&note).unwrap_or_default();
        if let Some((port, path)) = text.split_once('\n') {
            break (port.trim().to_string(), path.trim().to_string());
        }
        if start.elapsed() > Duration::from_secs(20) {
            return Err("The browser did not start in 20 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let err = |e: &dyn std::fmt::Display| format!("could not talk to the browser: {e}");
    let stream = TcpStream::connect(format!("127.0.0.1:{port}")).map_err(|e| err(&e))?;
    let (socket, _) =
        tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream).map_err(|e| err(&e))?;
    let wait = Some(Duration::from_millis(15));
    socket
        .get_ref()
        .set_read_timeout(wait)
        .map_err(|e| err(&e))?;
    Ok((tree, socket))
}

/// Follows the steps in a hidden browser with an empty profile. `home` completes addresses
/// that start with `/`. An error means nothing could be tried at all.
pub fn walk(acts: &[Act], home: Option<&str>, private: &Path) -> Result<Film, String> {
    let mut acts = acts.to_vec();
    if acts.is_empty() {
        return Err("There are no steps to follow".into());
    }
    if acts.len() > MOST_STEPS {
        return Err(format!(
            "At most {MOST_STEPS} steps, there are {}",
            acts.len()
        ));
    }
    for act in &mut acts {
        let Act::Open(url) = act else { continue };
        if url.starts_with('/') {
            let home = home.ok_or("Give the whole address, for example http://localhost:3000/")?;
            *url = format!("{}{url}", home.trim_end_matches('/'));
        } else if !url.contains("://") {
            *url = format!("http://{url}");
        }
        if !is_local(url) {
            return Err(format!("{url} is not a page of this computer"));
        }
    }
    if !matches!(acts[0], Act::Open(_)) {
        return Err("The first step has to open a page".into());
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (own, next) = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    sweep(private);
    let profile = private.join(format!("browser-{own}-{next}"));
    let _ = std::fs::remove_dir_all(&profile);
    std::fs::create_dir_all(&profile).map_err(|e| format!("could not make a folder: {e}"))?;
    let film = Page::open(&profile).and_then(|mut page| {
        let film = page.follow(&acts);
        page.close();
        film
    });
    // On a busy computer the browser takes many seconds to let go of its files, and the film is
    // ready now.
    std::thread::spawn(move || {
        for _ in 0..240 {
            if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    film
}

/// Removes what a browser left when Alibi closed before it could. The folder of a browser that
/// still runs cannot be renamed, so it stays whole.
fn sweep(private: &Path) {
    let own = format!("browser-{}-", std::process::id());
    for entry in std::fs::read_dir(private).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("browser-") && !name.starts_with(&own) {
            let gone = match name.ends_with(".old") {
                true => entry.path(),
                false => private.join(format!("{name}.old")),
            };
            if gone == entry.path() || std::fs::rename(entry.path(), &gone).is_ok() {
                let _ = std::fs::remove_dir_all(gone);
            }
        }
    }
}

struct Page {
    socket: WebSocket<TcpStream>,
    session: String,
    next: u64,
    start: Instant,
    film: Film,
    tree: Option<Tree>,
    /// The tab that is filmed.
    tab: String,
    /// Where the page wanted to take the browser, outside this computer.
    kept_from: Option<String>,
    /// Whether the field last typed into hides its text.
    secret: bool,
}

/// Finds what a person would call by that name, and says where it is.
const FIND: &str = r"(name, field) => {
  const plain = t => (t || '').replace(/\s+/g, ' ').trim().toLowerCase();
  const want = plain(name);
  const shown = e => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden'; };
  const fields = 'input,textarea,select,[contenteditable=true],[role=textbox],[role=combobox]';
  const all = field ? fields : 'button,a,input,select,textarea,label,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=switch],[onclick]';
  const names = e => [e.innerText, e.value && e.type !== 'password' ? e.value : '', e.placeholder, e.ariaLabel, e.title, e.name, e.id, e.alt, ...[...(e.labels || [])].map(l => l.innerText)].map(plain).filter(Boolean);
  let list = [...document.querySelectorAll(all)].filter(shown);
  let hit = list.find(e => names(e).includes(want)) || list.find(e => names(e).some(n => n.includes(want)));
  if (!hit && !field) hit = [...document.querySelectorAll('body *')].filter(e => shown(e) && plain(e.innerText) === want).pop();
  if (!hit && /^[#.\[]/.test(name)) { try { hit = document.querySelector(name); } catch {} }
  if (!hit) return { near: list.map(e => (e.innerText || e.placeholder || e.ariaLabel || e.name || '').trim().split('\n')[0]).filter(Boolean).slice(0, 8) };
  hit.scrollIntoView({ block: 'center', inline: 'center' });
  const r = hit.getBoundingClientRect();
  const secret = hit.type === 'password' || /password|one-time-code|cc-/.test(hit.autocomplete || '');
  return { x: r.x + r.width / 2, y: r.y + r.height / 2, secret };
}";

/// Looks for a text a person can read, and frames it.
const SEE: &str = r"(text) => {
  const plain = t => (t || '').replace(/\s+/g, ' ').trim().toLowerCase();
  const want = plain(text);
  const holds = e => plain(e.innerText).includes(want) || plain(e.type === 'password' ? '' : e.value).includes(want);
  let at = [...document.querySelectorAll('input,textarea')].find(holds) || (document.body && holds(document.body) ? document.body : null);
  if (!at) return false;
  for (let next = at; next; ) { at = next; next = [...at.children].find(holds); }
  at.scrollIntoView({ block: 'center' });
  const r = at.getBoundingClientRect();
  const b = document.createElement('div');
  b.style.cssText = `position:fixed;z-index:2147483646;pointer-events:none;border:3px solid #2f7de1;border-radius:8px;left:${r.x - 8}px;top:${r.y - 6}px;width:${r.width + 10}px;height:${r.height + 6}px`;
  document.documentElement.append(b);
  setTimeout(() => b.remove(), 1100);
  return true;
}";

/// Only one tab is filmed, so what would open in another opens in this one.
const ONE_TAB: &str = r"(() => {
  addEventListener('click', e => { const a = e.target.closest?.('a[target]'); if (a) a.target = '_self'; }, true);
  window.open = u => { if (u) location.href = u; return window; };
})()";

/// A pointer to follow with the eyes: a headless browser draws none.
const POINT: &str = r"(x, y, down) => {
  let d = document.getElementById('__alibi');
  if (!d) {
    d = document.createElement('div'); d.id = '__alibi';
    d.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;width:22px;height:22px;margin:-11px;border-radius:50%;background:rgba(47,125,225,.35);border:2px solid #2f7de1;left:50%;top:60%;transition:left .28s,top .28s,transform .12s';
    document.documentElement.append(d); d.getBoundingClientRect();
  }
  d.style.left = x + 'px'; d.style.top = y + 'px'; d.style.transform = down ? 'scale(.6)' : 'none';
}";

impl Page {
    fn open(profile: &Path) -> Result<Self, String> {
        let size = format!("--window-size={},{}", VIEW.0, VIEW.1);
        let (tree, socket) = launch(profile, &["--hide-scrollbars", &size])?;
        let mut page = Self {
            socket,
            session: String::new(),
            next: 0,
            start: Instant::now(),
            film: Film::default(),
            tree: Some(tree),
            tab: String::new(),
            kept_from: None,
            secret: true,
        };
        let made = page.call("Target.createTarget", json!({ "url": "about:blank" }))?;
        let target = json!({ "targetId": made["targetId"], "flatten": true });
        page.tab = made["targetId"].as_str().unwrap_or_default().into();
        let joined = page.call("Target.attachToTarget", target)?;
        // Any other tab stays stopped before it loads anything: nobody tells it to go on.
        page.call(
            "Target.setAutoAttach",
            json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
                    "filter": [{ "type": "page" }] }),
        )?;
        page.session = joined["sessionId"].as_str().unwrap_or_default().into();
        // Every page is asked about before it is requested, also after a redirect or a form.
        page.call(
            "Fetch.enable",
            json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document" }] }),
        )?;
        page.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": ONE_TAB }),
        )?;
        for domain in ["Page.enable", "Runtime.enable"] {
            page.call(domain, json!({}))?;
        }
        page.call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": VIEW.0, "height": VIEW.1, "deviceScaleFactor": 1, "mobile": false }),
        )?;
        page.call(
            "Page.startScreencast",
            json!({ "format": "jpeg", "quality": 78, "everyNthFrame": 1 }),
        )?;
        Ok(page)
    }

    fn close(&mut self) {
        self.session.clear();
        let _ = self.call("Browser.close", json!({}));
        if let Some(tree) = self.tree.take() {
            tree.kill();
        }
    }

    fn send(&mut self, method: &str, params: &Value) -> Result<u64, String> {
        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if !self.session.is_empty() {
            message["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|e| format!("the browser closed: {e}"))?;
        Ok(self.next)
    }

    /// One message from the browser, or none for now. Pictures are kept on the way.
    fn read(&mut self) -> Result<Option<Value>, String> {
        let message = match self.socket.read() {
            Ok(Message::Text(text)) => text,
            Ok(_) => return Ok(None),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(format!("the browser closed: {e}")),
        };
        let message: Value = serde_json::from_str(&message).unwrap_or_default();
        let params = &message["params"];
        match message["method"].as_str() {
            Some("Page.screencastFrame") => {
                let seen = json!({ "sessionId": params["sessionId"] });
                self.send("Page.screencastFrameAck", &seen)?;
                let at = self.start.elapsed().as_millis() as u64;
                let last = self.film.frames.last().map_or(0, |(at, _)| *at);
                let room = self.film.frames.len() < MOST_FRAMES;
                if room && (at >= last + BETWEEN || self.film.frames.is_empty()) {
                    self.keep(at, &params["data"]);
                }
            }
            Some("Runtime.exceptionThrown") => {
                let what = &params["exceptionDetails"];
                let text = what["exception"]["description"]
                    .as_str()
                    .or(what["text"].as_str());
                let line = text.and_then(|t| t.lines().next()).unwrap_or_default();
                if !line.is_empty() && self.film.errors.len() < 5 {
                    self.film.errors.push(crate::redact(line));
                }
            }
            Some("Fetch.requestPaused") => {
                let id = &params["requestId"];
                let url = params["request"]["url"].as_str().unwrap_or_default();
                if is_local(url) {
                    self.send("Fetch.continueRequest", &json!({ "requestId": id }))?;
                } else {
                    if params["frameId"] == self.tab {
                        let end = url.find(['?', '#']).unwrap_or(url.len());
                        self.kept_from = Some(url[..end].chars().take(200).collect());
                    }
                    let no = json!({ "requestId": id, "errorReason": "Aborted" });
                    self.send("Fetch.failRequest", &no)?;
                }
            }
            // An alert would stop the page for ever.
            Some("Page.javascriptDialogOpening") => {
                self.send("Page.handleJavaScriptDialog", &json!({ "accept": true }))?;
            }
            _ => {}
        }
        Ok(Some(message))
    }

    fn keep(&mut self, at: u64, picture: &Value) {
        if let Some(bytes) = picture.as_str().and_then(from_base64) {
            self.film.frames.push((at, bytes));
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, &params)?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if let Some(mut message) = self.read()?.filter(|m| m["id"] == id) {
                if let Some(why) = message["error"]["message"].as_str() {
                    return Err(format!("{method}: {why}"));
                }
                return Ok(message["result"].take());
            }
        }
        Err(format!("The page did not answer in 15 seconds ({method})"))
    }

    fn pause(&mut self, ms: u64) -> Result<(), String> {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.read()?;
        }
        Ok(())
    }

    fn run(&mut self, function: &str, with: &[Value]) -> Result<Value, String> {
        let with: Vec<String> = with.iter().map(Value::to_string).collect();
        let code = format!("({function})({})", with.join(","));
        let mut result = self.call(
            "Runtime.evaluate",
            json!({ "expression": code, "returnByValue": true }),
        )?;
        Ok(result["result"]["value"].take())
    }

    fn follow(&mut self, acts: &[Act]) -> Result<Film, String> {
        self.start = Instant::now();
        self.film.frames.clear();
        let mut lost = false;
        for act in acts {
            let went = if lost {
                None
            } else if self.start.elapsed() > LONGEST {
                Some(Err("The recording ran out of time".to_string()))
            } else {
                self.kept_from = None;
                let went = self.act(act);
                Some(match self.kept_from.take() {
                    Some(url) => Err(format!(
                        "This leads to {url}, outside this computer, so Alibi did not go"
                    )),
                    None => went,
                })
            };
            // What a failed check leaves can still be looked at; a failed click leaves nothing.
            lost |= matches!(went, Some(Err(_))) && !matches!(act, Act::See(_));
            if went.is_some() {
                self.pause(350)?;
                let shot = json!({ "format": "jpeg", "quality": 84 });
                let shot = self.call("Page.captureScreenshot", shot)?;
                let at = self.start.elapsed().as_millis() as u64;
                self.keep(at, &shot["data"]);
            }
            self.film.steps.push(Walked {
                label: match act {
                    Act::Type(text, place) if went.is_some() && !self.secret => {
                        format!("Type {text} into {place}")
                    }
                    _ => act.label(),
                },
                ok: went.as_ref().map(Result::is_ok),
                why: went.and_then(Result::err).unwrap_or_default(),
                frame: self.film.frames.len().saturating_sub(1),
            });
        }
        Ok(std::mem::take(&mut self.film))
    }

    fn act(&mut self, act: &Act) -> Result<(), String> {
        match act {
            Act::Open(url) => self.go(url),
            Act::Click(what) => {
                let at = self.find(what, false)?;
                self.click(at)
            }
            Act::Type(text, place) => {
                self.secret = true;
                let at = self.find(place, true)?;
                self.click(at)?;
                // What it held is replaced, as a person would.
                self.run(
                    "() => { const e = document.activeElement; if (e && e.select) e.select(); }",
                    &[],
                )?;
                let slow = text.chars().count() <= 40;
                let parts: Vec<String> = if slow {
                    text.chars().map(String::from).collect()
                } else {
                    vec![text.clone()]
                };
                for part in parts {
                    self.call("Input.insertText", json!({ "text": part }))?;
                    self.pause(35)?;
                }
                Ok(())
            }
            Act::Press(key) => {
                let (key, code, text) = match key.to_lowercase().as_str() {
                    "enter" | "return" => ("Enter", 13, "\r"),
                    "tab" => ("Tab", 9, ""),
                    "escape" | "esc" => ("Escape", 27, ""),
                    "space" => (" ", 32, " "),
                    "up" => ("ArrowUp", 38, ""),
                    "down" => ("ArrowDown", 40, ""),
                    "left" => ("ArrowLeft", 37, ""),
                    "right" => ("ArrowRight", 39, ""),
                    _ => return Err("Use Enter, Tab, Escape, Space or an arrow".into()),
                };
                for kind in ["keyDown", "keyUp"] {
                    let mut event = json!({ "type": kind, "key": key, "code": key,
                                            "windowsVirtualKeyCode": code });
                    if kind == "keyDown" && !text.is_empty() {
                        event["text"] = json!(text);
                    }
                    self.call("Input.dispatchKeyEvent", event)?;
                }
                Ok(())
            }
            Act::See(text) => {
                let end = Instant::now() + Duration::from_secs(5);
                loop {
                    if self.run(SEE, &[json!(text)])? == true {
                        return self.pause(450);
                    }
                    if Instant::now() > end {
                        return Err("The page does not show it".into());
                    }
                    self.pause(150)?;
                }
            }
            Act::Wait(seconds) => self.pause(seconds * 1000),
        }
    }

    fn go(&mut self, url: &str) -> Result<(), String> {
        let went = self.call("Page.navigate", json!({ "url": url }))?;
        if let Some(why) = went["errorText"].as_str() {
            let why = why.trim_start_matches("net::");
            return Err(format!(
                "The page does not open ({why}). Is its server running?"
            ));
        }
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            self.pause(60)?;
            if self.run("() => document.readyState", &[])? == "complete" {
                break;
            }
        }
        self.pause(400)?;
        // What was there before the first page is an empty tab.
        if self.film.steps.is_empty() {
            self.film
                .frames
                .retain(|(at, _)| at + 400 >= self.start.elapsed().as_millis() as u64);
        }
        let place = self.run("() => location.href", &[])?;
        if !place.as_str().is_some_and(is_local) {
            return Err("The page sent the browser away from this computer".into());
        }
        let code = self.run(
            "() => performance.getEntriesByType('navigation')[0]?.responseStatus || 0",
            &[],
        )?;
        match code.as_u64() {
            Some(code @ 400..) => Err(format!("The server answered {code}")),
            _ => Ok(()),
        }
    }

    fn find(&mut self, name: &str, field: bool) -> Result<(f64, f64), String> {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let found = self.run(FIND, &[json!(name), json!(field)])?;
            if let (Some(x), Some(y)) = (found["x"].as_f64(), found["y"].as_f64()) {
                self.secret = found["secret"] != false;
                return Ok((x, y));
            }
            if Instant::now() > end {
                let near = found["near"].as_array().map_or(&[][..], Vec::as_slice);
                let near: Vec<&str> = near.iter().filter_map(Value::as_str).collect();
                return Err(match near.is_empty() {
                    true => "There is nothing with that name".into(),
                    false => format!(
                        "There is nothing with that name. There is: {}",
                        near.join(", ")
                    ),
                });
            }
            self.pause(150)?;
        }
    }

    fn click(&mut self, (x, y): (f64, f64)) -> Result<(), String> {
        let point = |down: bool| [json!(x), json!(y), json!(down)];
        self.run(POINT, &point(false))?;
        self.pause(320)?;
        self.run(POINT, &point(true))?;
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let button = if kind == "mouseMoved" { "none" } else { "left" };
            self.call(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": button, "clickCount": 1 }),
            )?;
        }
        self.pause(130)?;
        // The click may have opened another page, where there is no pointer to lift.
        let _ = self.run(POINT, &point(false));
        Ok(())
    }
}

pub(crate) fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for b in text.bytes().filter(|b| *b != b'=') {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_read_as_a_small_model_would_write_them() {
        let read = |line| Act::parse(line);
        assert_eq!(
            read("1. Open: http://localhost:3000/cart"),
            Some(Act::Open("http://localhost:3000/cart".into()))
        );
        assert_eq!(
            read("- click \"Add notebook\""),
            Some(Act::Click("Add notebook".into()))
        );
        assert_eq!(
            read("type `ON` into Province"),
            Some(Act::Type("ON".into(), "Province".into()))
        );
        assert_eq!(read("see $113.00"), Some(Act::See("$113.00".into())));
        assert_eq!(read("wait 2 seconds"), Some(Act::Wait(2)));
        assert_eq!(read("Then I looked at the page"), None);
    }

    #[test]
    fn only_pages_of_this_computer_are_opened() {
        for url in [
            "http://localhost:3000/a",
            "https://127.0.0.1",
            "http://[::1]:80/",
            "http://shop.localhost/",
        ] {
            assert!(is_local(url), "{url}");
        }
        for url in [
            "http://localhost.evil.com/",
            "http://localhost@evil.com/",
            "http://localhost:x@evil.com/",
            "file:///C:/",
            "http://evil.com/localhost",
            "http://localhost\\@evil.com",
        ] {
            assert!(!is_local(url), "{url}");
        }
    }

    #[test]
    fn a_film_reads_back_as_it_was_written() {
        let film = Film {
            frames: vec![(0, vec![1, 2, 3]), (90, vec![4])],
            steps: vec![Walked {
                label: "See it".into(),
                ok: Some(true),
                why: String::new(),
                frame: 1,
            }],
            errors: vec!["Oh".into()],
        };
        let bytes = film.to_bytes();
        assert_eq!(Film::from_bytes(&bytes), Some(film));
        assert_eq!(Film::from_bytes(&bytes[..bytes.len() - 1]), None);
        assert_eq!(from_base64("QWxpYmk="), Some(b"Alibi".to_vec()));
    }
}
