//! How much of each account is used, one beside the other.

use std::sync::mpsc;

use alibi_agents::limits::{Limit, chatgpt};
use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::chrome::{NEAR, meter};
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// How often ChatGPT is asked: while Codex works, and otherwise.
const SOON: Millis = 3 * 60_000;
const LATER: Millis = 15 * 60_000;
const HOURS: u64 = 60;
const WEEK: u64 = 7 * 24 * HOURS;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Account {
    Claude,
    ChatGpt,
}

impl Account {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
        }
    }
}

#[derive(Default)]
pub struct Limits {
    chatgpt: Vec<Limit>,
    asked: Millis,
    news: Option<mpsc::Receiver<Option<Vec<Limit>>>>,
}

fn span(minutes: u64) -> String {
    match minutes {
        WEEK => "week".into(),
        m if m % (24 * HOURS) == 0 => count((m / 24 / HOURS) as usize, "day", "days"),
        m => format!("{} h", (m as f32 / HOURS as f32).round()),
    }
}

/// The one that ends first.
fn tightest(limits: &[Limit]) -> Option<Limit> {
    limits
        .iter()
        .copied()
        .max_by(|a, b| a.used.total_cmp(&b.used))
}

impl Alibi {
    /// Asks Codex again when it is time, away from the window's thread.
    pub fn look_at_limits(&mut self, codex_works: bool) {
        if let Some(news) = &self.limits.news {
            match news.try_recv() {
                Ok(found) => {
                    self.limits.news = None;
                    // Without an answer the last one stands until it starts again.
                    if let Some(found) = found {
                        self.limits.chatgpt = found;
                        self.moved = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.limits.news = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        let wait = if codex_works { SOON } else { LATER };
        if self.is_demo() || now() - self.limits.asked < wait {
            return;
        }
        self.limits.asked = now();
        let (out, news) = mpsc::channel();
        self.limits.news = Some(news);
        std::thread::spawn(move || _ = out.send(chatgpt()));
    }

    /// What is known of an account. A limit that started again since then is not.
    pub fn limits_of(&self, account: Account) -> Vec<Limit> {
        let mut limits = match account {
            Account::Claude => self.limits_of_claude(),
            Account::ChatGpt if self.is_demo() => vec![Limit {
                minutes: WEEK,
                used: 14.,
                resets: Some(self.now + 3 * 86_400_000),
            }],
            Account::ChatGpt => self.limits.chatgpt.clone(),
        };
        limits.retain(|l| l.resets.is_none_or(|at| at > self.now));
        limits
    }

    /// By the last session that said it.
    fn limits_of_claude(&self) -> Vec<Limit> {
        let said = self.world.agents.keys().map(|id| self.world.usage(*id));
        let last = said
            .filter(|u| u.five_hour_percent.is_some() || u.seven_day_percent.is_some())
            .max_by_key(|u| u.at);
        let Some(u) = last else { return Vec::new() };
        let all = [
            (5 * HOURS, u.five_hour_percent, u.five_hour_resets),
            (WEEK, u.seven_day_percent, u.seven_day_resets),
        ];
        let known = |(minutes, used, resets): (_, Option<f32>, _)| {
            Some(Limit {
                minutes,
                used: used?,
                resets,
            })
        };
        all.into_iter().filter_map(known).collect()
    }

    /// The accounts at the foot of the window. In a narrow one, only the limit that ends first.
    pub fn draw_limits(&self, tight: bool, p: &Palette) -> Vec<AnyElement> {
        let accounts = [Account::Claude, Account::ChatGpt];
        let all = accounts.into_iter().filter_map(|account| {
            let mut limits = self.limits_of(account);
            if tight {
                limits = tightest(&limits).into_iter().collect();
            }
            (!limits.is_empty()).then_some((account, limits))
        });
        all.map(|(account, limits)| {
            let words = limits
                .iter()
                .map(|l| format!("{:.0} % of the {} limit", l.used, span(l.minutes)));
            let words = words.collect::<Vec<_>>().join(", ");
            spoken(account.name(), format!("{}: {words}", account.name()))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .child(div().text_color(p.text).child(account.name()))
                .children(limits.into_iter().map(|l| {
                    let near = l.used >= NEAR;
                    let back = l.resets.filter(|_| near);
                    let color = if near { p.warn } else { p.muted };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(span(l.minutes))
                        .child(meter(l.used, 40., color, p))
                        .child(div().text_color(color).child(format!("{:.0} %", l.used)))
                        .children(back.map(|at| format!("back {}", self.clock(at))))
                }))
                .into_any_element()
        })
        .collect()
    }

    /// For who chooses which one to start with.
    pub fn limit_note(&self, account: Account, p: &Palette) -> Option<Div> {
        let limit = tightest(&self.limits_of(account))?;
        let near = limit.used >= NEAR;
        let back = limit.resets.filter(|_| near);
        let back = back.map_or(String::new(), |at| format!(", back {}", self.clock(at)));
        let said = format!(
            "{:.0} % of its {} is used{back}",
            limit.used,
            span(limit.minutes)
        );
        Some(
            div()
                .mt(px(4.))
                .when(near, |d| d.text_color(p.warn))
                .when(!near, |d| d.text_color(p.muted))
                .child(said),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_limit_is_named_by_how_long_it_lasts() {
        assert_eq!(
            [300, WEEK, 1_440, 43_200].map(span),
            ["5 h", "week", "1 day", "30 days"]
        );
    }
}
