//! The pull request of each session, with its review and its checks.

use std::collections::HashMap;
use std::sync::mpsc;

use alibi_agents::pulls::{Checks, Pull, Review, checks};
use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// How often GitHub is asked: while checks run, and otherwise.
const SOON: Millis = 45_000;
const LATER: Millis = 5 * 60_000;

/// The address of one, and its checks if GitHub told.
type Answer = (String, Option<Checks>);

pub struct Pulls {
    known: HashMap<String, Checks>,
    asked: HashMap<String, Millis>,
    news: (mpsc::Sender<Answer>, mpsc::Receiver<Answer>),
}

impl Default for Pulls {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            asked: HashMap::new(),
            news: mpsc::channel(),
        }
    }
}

/// The one thing to know about it, with its colour and its mark.
fn word(pull: &Pull, checks: Option<&Checks>, p: &Palette) -> (&'static str, String, Hsla) {
    if let Some(failed) = checks.map(|c| c.failed.len()).filter(|n| *n > 0) {
        let said = format!("{} failed", count(failed, "check", "checks"));
        return ("failed", said, p.bad);
    }
    if pull.review == Some(Review::ChangesAsked) {
        return ("question", "changes asked".into(), p.warn);
    }
    if checks.is_some_and(|c| c.running > 0) {
        return ("ring", "checks running".into(), p.info);
    }
    match pull.review {
        Some(Review::Approved) => ("proven", "approved".into(), p.good),
        Some(Review::Draft) => ("", "draft".into(), p.muted),
        _ if checks.is_some_and(|c| c.passed > 0) => {
            ("proven", "checks passed, waits for review".into(), p.muted)
        }
        _ => ("", "waits for review".into(), p.muted),
    }
}

impl Alibi {
    pub fn pull_of(&self, session: Id) -> Option<(Pull, Option<Checks>)> {
        if self.is_demo() {
            return self.made_up_pull(session);
        }
        let pull = self.live.get(&session)?.translator.pull()?.clone();
        let checks = self.pulls.known.get(&pull.url).cloned();
        Some((pull, checks))
    }

    /// The demo shows one of each kind.
    fn made_up_pull(&self, session: Id) -> Option<(Pull, Option<Checks>)> {
        let name = &self.world.agents.get(&session)?.name;
        let (number, review, passed, failed) = match name.as_str() {
            "Checkout rewrite" => (214, Review::Pending, 6, vec!["e2e".to_string()]),
            "Login hardening" => (209, Review::Approved, 7, Vec::new()),
            _ => return None,
        };
        let pull = Pull {
            number,
            url: String::new(),
            review: Some(review),
        };
        let checks = Checks {
            passed,
            running: 0,
            failed,
        };
        Some((pull, Some(checks)))
    }

    /// Asks again for those that may have changed, away from the window's thread.
    pub fn look_at_pulls(&mut self) {
        while let Ok((url, checks)) = self.pulls.news.1.try_recv() {
            match checks {
                Some(checks) => _ = self.pulls.known.insert(url, checks),
                None => _ = self.pulls.known.remove(&url),
            }
        }
        let open = self.live.values().filter(|l| !l.is_closed());
        let open: Vec<(Pull, String)> = open
            .filter_map(|l| Some((l.translator.pull()?.clone(), l.root.clone())))
            .collect();
        for (pull, folder) in open {
            let runs = self.pulls.known.get(&pull.url);
            let wait = match runs.is_some_and(|c| c.running > 0) {
                true => SOON,
                false => LATER,
            };
            let last = self.pulls.asked.get(&pull.url);
            if last.is_some_and(|at| now() - at < wait) {
                continue;
            }
            self.pulls.asked.insert(pull.url.clone(), now());
            let out = self.pulls.news.0.clone();
            std::thread::spawn(move || {
                let found = checks(&pull, folder.as_ref());
                let _ = out.send((pull.url, found));
            });
        }
    }

    /// Its number and how it goes. A click opens the page.
    pub fn pull_chip(
        &self,
        session: Id,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let p = palette(cx);
        let (pull, checks) = self.pull_of(session)?;
        let (mark, said, color) = word(&pull, checks.as_ref(), &p);
        let ink = match mark {
            "failed" | "question" => p.text,
            _ => p.muted,
        };
        let failed = checks.map(|c| c.failed.join(", ")).unwrap_or_default();
        let name = match failed.as_str() {
            "" => format!("Open pull request {}, {said}", pull.number),
            failed => format!("Open pull request {}, {said}: {failed}", pull.number),
        };
        let chip = div()
            .id((place, session as u64))
            .named(name, &p)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(7.))
            .py(px(2.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .hover(|s| s.bg(p.line))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if this.is_demo() {
                    this.problem = Some("The demo has no real pull request to open.".into());
                    return cx.notify();
                }
                cx.open_url(&pull.url);
            }))
            .child(icon("pull", 13., p.muted))
            .child(div().text_color(p.muted).child(format!("{}", pull.number)))
            .when(!mark.is_empty(), |d| d.child(icon(mark, 12., color)))
            .child(div().text_color(ink).child(said));
        Some(chip)
    }
}
