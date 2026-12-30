//! The sessions that are open outside Alibi, only to know that they are there.

use std::sync::mpsc;

use alibi_agents::elsewhere::{Doing, Elsewhere};
use alibi_agents::programs;
use alibi_core::*;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::live::folder_name;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

const MOST: usize = 8;

pub struct Outside {
    found: Vec<Elsewhere>,
    /// Somebody is asking right now.
    asking: bool,
    news: (mpsc::Sender<Vec<Elsewhere>>, mpsc::Receiver<Vec<Elsewhere>>),
}

impl Default for Outside {
    fn default() -> Self {
        Self {
            found: Vec::new(),
            asking: false,
            news: mpsc::channel(),
        }
    }
}

fn made_up(at: Millis) -> Vec<Elsewhere> {
    let one = |name: &str, folder: &str, doing: Doing, minutes: i64| Elsewhere {
        session: name.into(),
        name: name.into(),
        folder: folder.into(),
        doing,
        since: at - minutes * 60_000,
    };
    vec![
        one(
            "Price list import",
            "C:\\work\\back office",
            Doing::Works,
            25,
        ),
        one(
            "Release notes",
            "C:\\work\\handbook",
            Doing::Waits("permission prompt".into()),
            7,
        ),
    ]
}

impl Alibi {
    /// Asks the programs who is open, while somebody looks at the page that shows it.
    pub fn look_elsewhere(&mut self, window: &Window) {
        if self.is_demo() || self.view != View::Work || !window.is_window_active() {
            return;
        }
        if !std::mem::replace(&mut self.outside.asking, true) {
            let out = self.outside.news.0.clone();
            std::thread::spawn(move || out.send(programs::elsewhere()));
        }
    }

    /// Whether the list is another one now.
    pub fn hear_elsewhere(&mut self) -> bool {
        let Ok(found) = self.outside.news.1.try_recv() else {
            return false;
        };
        self.outside.asking = false;
        let new = found != self.outside.found;
        self.outside.found = found;
        new
    }

    /// Those that are open somewhere else, who waits first.
    pub fn elsewhere(&self, cx: &App) -> Option<Div> {
        let p = palette(cx);
        let mut all = match self.is_demo() {
            true => made_up(self.now),
            false => self.outside.found.clone(),
        };
        let agents = self.world.agents.values();
        let ours: Vec<&str> = agents.filter_map(|a| a.external_id.as_deref()).collect();
        all.retain(|e| !ours.contains(&e.session.as_str()));
        all.sort_by_key(|e| {
            let rank = match e.doing {
                Doing::Waits(_) => 0,
                Doing::Failed => 1,
                Doing::Works => 2,
                Doing::Idle => 3,
            };
            (rank, std::cmp::Reverse(e.since))
        });
        if all.is_empty() {
            return None;
        }
        let more = all.len().saturating_sub(MOST);
        let rows = all.into_iter().take(MOST).enumerate().map(|(i, e)| {
            let (mark, color, word) = match &e.doing {
                Doing::Waits(why) => ("question", p.warn, format!("Waits: {why}")),
                Doing::Failed => ("failed", p.bad, "Failed".into()),
                Doing::Works => ("ring", p.info, "Working".into()),
                Doing::Idle => ("ring", p.muted, "Quiet".into()),
            };
            let ink = match &e.doing {
                Doing::Waits(_) | Doing::Failed => p.text,
                Doing::Works | Doing::Idle => p.muted,
            };
            let place = folder_name(e.folder.as_ref());
            let name = if e.name.is_empty() {
                place.clone()
            } else {
                e.name
            };
            spoken(("elsewhere", i), format!("{name}, in {place}. {word}"))
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(6.))
                .child(icon(mark, 14., color))
                .child(div().min_w_0().truncate().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.muted)
                        .child(place),
                )
                .child(div().flex_none().text_color(ink).child(word))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_right()
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(lasted((self.now - e.since).max(0))),
                )
        });
        let rows: Vec<_> = rows.collect();
        let small = || div().text_size(px(12.)).text_color(p.muted);
        Some(
            div()
                .mt(px(18.))
                .child(small_title("Open outside Alibi", &p))
                .child(
                    small().child(
                        "Answer these where you opened them. Alibi cannot check their work.",
                    ),
                )
                .children(rows)
                .children((more > 0).then(|| small().child(format!("{more} more")))),
        )
    }
}
