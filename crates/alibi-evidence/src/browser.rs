//! A browser for the user, drawn by Alibi: the Edge or Chrome of this computer, hidden, with a
//! profile of its own. What it shows arrives as pictures, and what the user does goes back.

use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::rerun::Tree;
use crate::walk::{from_base64, launch};

const PLACE: Duration = Duration::from_millis(700);

/// Held keys, as the browser counts them.
pub const ALT: u8 = 1;
pub const CTRL: u8 = 2;
pub const SHIFT: u8 = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Go(String),
    Back,
    Forward,
    Reload,
    /// In points.
    Size(u32, u32),
    /// Nobody looks, so it draws nothing.
    Shown(bool),
    Move {
        at: (f64, f64),
        held: bool,
    },
    Press {
        at: (f64, f64),
        /// `left` or `right`.
        button: &'static str,
        down: bool,
        times: usize,
        keys: u8,
    },
    Wheel {
        at: (f64, f64),
        by: (f64, f64),
        keys: u8,
    },
    Text(String),
    Key(Key, u8),
    /// What is selected comes back as `Seen::Copied`, and goes away if it is cut.
    Copy {
        cut: bool,
    },
    /// Selects all there is.
    All,
    /// To what the page asks in a box of its own.
    Reply(bool),
}

/// A key that is not text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: &'static str,
    pub code: u32,
    /// What it writes, for the few that do.
    pub text: &'static str,
}

/// The key that the window calls `name`, if a page has something to do with it.
pub fn key(name: &str) -> Option<Key> {
    let key = |name, code, text| Some(Key { name, code, text });
    match name {
        "enter" => key("Enter", 13, "\r"),
        "tab" => key("Tab", 9, ""),
        "backspace" => key("Backspace", 8, ""),
        "delete" => key("Delete", 46, ""),
        "escape" => key("Escape", 27, ""),
        "left" => key("ArrowLeft", 37, ""),
        "up" => key("ArrowUp", 38, ""),
        "right" => key("ArrowRight", 39, ""),
        "down" => key("ArrowDown", 40, ""),
        "home" => key("Home", 36, ""),
        "end" => key("End", 35, ""),
        "pageup" => key("PageUp", 33, ""),
        "pagedown" => key("PageDown", 34, ""),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    /// A JPEG of the page.
    Frame(Vec<u8>),
    At {
        url: String,
        title: String,
    },
    Copied(String),
    /// The page waits for an answer to this. `false` when it only says it.
    Asks {
        text: String,
        choice: bool,
    },
    /// Why there is no browser any more.
    Ended(String),
}

/// Goes away with everything it opened when it is dropped.
pub struct Browser {
    orders: mpsc::Sender<Do>,
    seen: mpsc::Receiver<Seen>,
}

impl Browser {
    /// It starts away from the caller, and `Seen::Ended` says why if it could not.
    /// `scale` is how many pixels of the screen a point has.
    pub fn start(profile: PathBuf, scale: f64) -> Self {
        let (orders, todo) = mpsc::channel();
        let (tell, seen) = mpsc::channel();
        std::thread::spawn(move || {
            let made = std::fs::create_dir_all(&profile);
            let made = made.map_err(|e| format!("could not write {}: {e}", profile.display()));
            let tabs = made.and_then(|()| Tabs::open(&profile, scale, tell.clone()));
            if let Err(why) = tabs.and_then(|mut tabs| tabs.follow(&todo)) {
                let _ = tell.send(Seen::Ended(why));
            }
        });
        Self { orders, seen }
    }

    pub fn order(&self, what: Do) {
        let _ = self.orders.send(what);
    }

    pub fn seen(&self) -> &mpsc::Receiver<Seen> {
        &self.seen
    }
}

/// The address that somebody means by what they wrote. Only pages of the web: a file of this
/// computer or a script is not one.
pub fn address(written: &str) -> Option<String> {
    let written = written.trim();
    if written.is_empty() || written.contains(char::is_whitespace) {
        return None;
    }
    let lower = written.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(written.into());
    }
    let host = lower.split(['/', '?', '#']).next().unwrap_or_default();
    let (name, port) = host.rsplit_once(':').unwrap_or((host, ""));
    // `javascript:...` and `file:...` have no port after the colon.
    if name.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let here = name == "localhost" || name.ends_with(".localhost") || name == "127.0.0.1";
    if !here && !name.contains('.') {
        return None;
    }
    let way = if here { "http" } else { "https" };
    Some(format!("{way}://{written}"))
}

struct Tab {
    target: String,
    session: String,
    /// What the page calls itself and where it is, to tell it again when the one over it goes.
    at: (String, String),
}

struct Tabs {
    socket: WebSocket<TcpStream>,
    /// Closes the browser with it.
    _tree: Tree,
    tell: mpsc::Sender<Seen>,
    next: u64,
    /// The pages that wait for an answer, the last one on show.
    asking: Vec<String>,
    /// The last one is on show. A page that opens another one waits under it.
    tabs: Vec<Tab>,
    size: (u32, u32),
    scale: f64,
    shown: bool,
    /// The question whose answer is a text to copy.
    copying: Option<u64>,
    /// The question about where the page has been, and the way to go in it.
    going: Option<(u64, i64)>,
    /// The question about where the page is, and when it was asked: a page that changes its own
    /// title tells nobody.
    placing: (u64, Instant),
}

/// What is selected, never of a hidden field.
const SELECTED: &str = r"(cut => {
  const e = document.activeElement;
  let text = String(getSelection());
  if (e && typeof e.selectionStart === 'number' && e.type !== 'password') text = e.value.slice(e.selectionStart, e.selectionEnd) || text;
  if (cut && text) document.execCommand('delete');
  return text;
})";

impl Tabs {
    fn open(
        profile: &std::path::Path,
        scale: f64,
        tell: mpsc::Sender<Seen>,
    ) -> Result<Self, String> {
        // The pictures only have the sharpness that the browser itself was started with.
        let sharp = format!("--force-device-scale-factor={scale}");
        let (tree, socket) = launch(profile, &["--window-size=1280,800", &sharp])?;
        let mut tabs = Self {
            socket,
            _tree: tree,
            tell,
            next: 0,
            tabs: Vec::new(),
            size: (1280, 800),
            scale,
            shown: true,
            copying: None,
            asking: Vec::new(),
            going: None,
            placing: (0, Instant::now()),
        };
        // Nothing gets into this computer from here.
        tabs.send(
            None,
            "Browser.setDownloadBehavior",
            json!({ "behavior": "deny" }),
        )?;
        tabs.send(
            None,
            "Target.setDiscoverTargets",
            json!({ "discover": true, "filter": [{ "type": "page" }] }),
        )?;
        tabs.send(
            None,
            "Target.setAutoAttach",
            json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
                    "filter": [{ "type": "page" }] }),
        )?;
        Ok(tabs)
    }

    fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<u64, String> {
        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|_| "The browser closed.".to_string())?;
        Ok(self.next)
    }

    /// To the page on show.
    fn ask(&mut self, method: &str, params: Value) -> Result<u64, String> {
        let session = self.tabs.last().map(|t| t.session.clone());
        self.send(Some(&session.unwrap_or_default()), method, params)
    }

    fn draw(&mut self) -> Result<(), String> {
        let ((width, height), scale) = (self.size, self.scale);
        self.ask(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": scale, "mobile": false }),
        )?;
        // Without it, the one that is on goes on with the old size.
        self.ask("Page.stopScreencast", json!({}))?;
        if self.shown {
            let real = |n: u32| (f64::from(n) * scale).ceil() as u32;
            self.ask(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 82, "everyNthFrame": 1,
                        "maxWidth": real(width), "maxHeight": real(height) }),
            )?;
        }
        Ok(())
    }

    fn follow(&mut self, todo: &mpsc::Receiver<Do>) -> Result<(), String> {
        // Orders from before there was a page wait for it.
        loop {
            self.hear()?;
            if self.shown && !self.tabs.is_empty() && self.placing.1.elapsed() > PLACE {
                let id = self.ask("Page.getNavigationHistory", json!({}))?;
                self.placing = (id, Instant::now());
            }
            while !self.tabs.is_empty() {
                match todo.try_recv() {
                    Ok(what) => self.act(what)?,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        // Politely, so it writes down what the user is signed in to.
                        let _ = self.send(None, "Browser.close", json!({}));
                        for _ in 0..200 {
                            if self.socket.read().is_err_and(|e| !is_quiet(&e)) {
                                break;
                            }
                        }
                        return Ok(());
                    }
                }
            }
        }
    }

    fn act(&mut self, what: Do) -> Result<(), String> {
        let (x, y) = match &what {
            Do::Move { at, .. } | Do::Press { at, .. } | Do::Wheel { at, .. } => *at,
            _ => (0., 0.),
        };
        match what {
            Do::Go(url) => {
                if let Some(url) = address(&url) {
                    self.ask("Page.navigate", json!({ "url": url }))?;
                }
            }
            Do::Back | Do::Forward => {
                let way = if what == Do::Back { -1 } else { 1 };
                let id = self.ask("Page.getNavigationHistory", json!({}))?;
                self.going = Some((id, way));
            }
            Do::Reload => _ = self.ask("Page.reload", json!({}))?,
            Do::Size(width, height) => {
                self.size = (width.max(1), height.max(1));
                self.draw()?;
            }
            Do::Shown(shown) => {
                self.shown = shown;
                self.draw()?;
            }
            Do::Move { held, .. } => {
                let (button, buttons) = if held { ("left", 1) } else { ("none", 0) };
                let to = json!({ "type": "mouseMoved", "x": x, "y": y, "button": button,
                                 "buttons": buttons });
                self.ask("Input.dispatchMouseEvent", to)?;
            }
            Do::Press {
                button,
                down,
                times,
                keys,
                ..
            } => {
                let kind = if down {
                    "mousePressed"
                } else {
                    "mouseReleased"
                };
                let to = json!({ "type": kind, "x": x, "y": y, "button": button,
                                 "clickCount": times, "modifiers": keys });
                self.ask("Input.dispatchMouseEvent", to)?;
            }
            Do::Wheel { by, keys, .. } => {
                let to = json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": by.0,
                                 "deltaY": by.1, "modifiers": keys });
                self.ask("Input.dispatchMouseEvent", to)?;
            }
            Do::Text(text) => {
                let mut letters = text.chars();
                match (letters.next(), letters.next()) {
                    // As a key, because some pages listen to those.
                    (Some(one), None) if !one.is_control() => {
                        let down = json!({ "type": "keyDown", "key": text, "text": text });
                        self.ask("Input.dispatchKeyEvent", down)?;
                        let up = json!({ "type": "keyUp", "key": text });
                        self.ask("Input.dispatchKeyEvent", up)?;
                    }
                    _ => _ = self.ask("Input.insertText", json!({ "text": text }))?,
                }
            }
            Do::Key(key, keys) => {
                let mut down = json!({ "type": "rawKeyDown", "key": key.name, "code": key.name,
                                       "windowsVirtualKeyCode": key.code, "modifiers": keys });
                if !key.text.is_empty() {
                    down["type"] = json!("keyDown");
                    down["text"] = json!(key.text);
                }
                self.ask("Input.dispatchKeyEvent", down.clone())?;
                down["type"] = json!("keyUp");
                down["text"] = Value::Null;
                self.ask("Input.dispatchKeyEvent", without_nothing(down))?;
            }
            Do::Copy { cut } => {
                let code = format!("{SELECTED}({cut})");
                let ask = json!({ "expression": code, "returnByValue": true });
                self.copying = Some(self.ask("Runtime.evaluate", ask)?);
            }
            Do::All => {
                let all = json!({ "type": "rawKeyDown", "key": "a", "code": "KeyA",
                                  "modifiers": CTRL, "commands": ["selectAll"] });
                self.ask("Input.dispatchKeyEvent", all)?;
                let up = json!({ "type": "keyUp", "key": "a", "code": "KeyA" });
                self.ask("Input.dispatchKeyEvent", up)?;
            }
            Do::Reply(yes) => {
                // The page that asked may be under another one.
                if let Some(who) = self.asking.pop() {
                    let yes = json!({ "accept": yes });
                    self.send(Some(&who), "Page.handleJavaScriptDialog", yes)?;
                }
            }
        }
        Ok(())
    }

    fn is_at(&mut self, target: &str, url: &Value, title: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let at = (text(url), text(title));
        let tab = self.tabs.iter_mut().find(|t| t.target == target);
        if let Some(tab) = tab.filter(|t| t.at != at) {
            tab.at = at;
            self.tell_place();
        }
    }

    fn tell_place(&self) {
        if let Some(tab) = self.tabs.last() {
            let (url, title) = tab.at.clone();
            let _ = self.tell.send(Seen::At { url, title });
        }
    }

    /// One message from the browser, if there is any.
    fn hear(&mut self) -> Result<(), String> {
        let message = match self.socket.read() {
            Ok(Message::Text(text)) => text,
            Ok(_) => return Ok(()),
            Err(e) if is_quiet(&e) => return Ok(()),
            Err(_) => return Err("The browser closed.".into()),
        };
        let message: Value = serde_json::from_str(&message).unwrap_or_default();
        let (from, params) = (&message["sessionId"], &message["params"]);
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let on_show = self.tabs.last().is_some_and(|t| *from == t.session);
        match message["method"].as_str() {
            Some("Target.attachedToTarget") => {
                let info = &params["targetInfo"];
                if self.shown && !self.tabs.is_empty() {
                    self.ask("Page.stopScreencast", json!({}))?;
                }
                self.tabs.push(Tab {
                    target: text(&info["targetId"]),
                    session: text(&params["sessionId"]),
                    at: (text(&info["url"]), text(&info["title"])),
                });
                self.ask("Page.enable", json!({}))?;
                self.draw()?;
                // It waited until somebody was listening to it.
                self.ask("Runtime.runIfWaitingForDebugger", json!({}))?;
                self.tell_place();
            }
            Some("Target.detachedFromTarget") => {
                self.tabs.retain(|t| params["sessionId"] != t.session);
                if self.tabs.is_empty() {
                    return Err("The page closed itself.".into());
                }
                self.draw()?;
                self.tell_place();
            }
            Some("Target.targetInfoChanged") => {
                let info = &params["targetInfo"];
                self.is_at(&text(&info["targetId"]), &info["url"], &info["title"]);
            }
            Some("Page.screencastFrame") => {
                let session = text(from);
                let seen = json!({ "sessionId": params["sessionId"] });
                self.send(Some(&session), "Page.screencastFrameAck", seen)?;
                let picture = params["data"].as_str().and_then(from_base64);
                if let Some(picture) = picture.filter(|_| on_show) {
                    let _ = self.tell.send(Seen::Frame(picture));
                }
            }
            Some("Page.javascriptDialogOpening") => {
                self.asking.push(text(from));
                let _ = self.tell.send(Seen::Asks {
                    text: text(&params["message"]).chars().take(300).collect(),
                    choice: params["type"] != "alert",
                });
            }
            _ => {}
        }
        let id = message["id"].as_u64();
        if id.is_some() && id == self.copying {
            self.copying = None;
            let copied = text(&message["result"]["result"]["value"]);
            if !copied.is_empty() {
                let _ = self.tell.send(Seen::Copied(copied));
            }
        }
        if id == Some(self.placing.0) && on_show {
            let past = &message["result"];
            let at = past["currentIndex"].as_u64().unwrap_or_default() as usize;
            let entry = &past["entries"][at];
            let target = self.tabs.last().map(|t| t.target.clone());
            self.is_at(&target.unwrap_or_default(), &entry["url"], &entry["title"]);
        }
        if let Some((_, way)) = self.going.take_if(|(asked, _)| id == Some(*asked)) {
            let past = &message["result"];
            let to = past["currentIndex"].as_i64().unwrap_or_default() + way;
            let to = usize::try_from(to).ok();
            if let Some(entry) = to.and_then(|to| past["entries"][to]["id"].as_i64()) {
                self.ask("Page.navigateToHistoryEntry", json!({ "entryId": entry }))?;
            }
        }
        Ok(())
    }
}

/// The browser wants a text or no such field.
fn without_nothing(mut value: Value) -> Value {
    if let Some(all) = value.as_object_mut() {
        all.retain(|_, v| !v.is_null());
    }
    value
}

/// Whether there is only nothing to read for now.
fn is_quiet(e: &tungstenite::Error) -> bool {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    matches!(e, tungstenite::Error::Io(e) if matches!(e.kind(), WouldBlock | TimedOut))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_of_the_web_are_an_address() {
        let same = |text: &str, url: &str| assert_eq!(address(text).as_deref(), Some(url));
        same("localhost:5173/cart", "http://localhost:5173/cart");
        same(" example.com ", "https://example.com");
        same("https://example.com/a?b", "https://example.com/a?b");
        same(
            "example.com/?to=http://a.b",
            "https://example.com/?to=http://a.b",
        );
        for no in [
            "",
            "two words",
            "file:///C:/secret.txt",
            "javascript:alert(1)",
            "C:\\secret.txt",
            "chrome://settings",
            "nothing",
            "data:text/html,x",
        ] {
            assert_eq!(address(no), None, "{no}");
        }
    }
}
