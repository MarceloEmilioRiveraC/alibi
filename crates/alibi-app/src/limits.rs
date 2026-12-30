//! How much of each account is used, one beside the other: in a line at the foot of the window, and
//! all of them with their sessions in the panel that opens there.

use std::collections::HashMap;
use std::sync::mpsc;

use alibi_agents::programs::{self, Limit, Program};
use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::chrome::{NEAR, meter};
use crate::overlay::Overlay;
use crate::sidebar::standing_mark;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// How often the programs that can be asked are asked: while a worker uses the account, and
/// otherwise.
const SOON: Millis = 3 * 60_000;
const LATER: Millis = 15 * 60_000;
const HOURS: u64 = 60;
const WEEK: u64 = 7 * 24 * HOURS;
/// The sessions of one account that fit in the panel.
const MOST: usize = 4;

/// By the id of the program.
type Told = HashMap<&'static str, (Millis, Vec<Limit>)>;

#[derive(Default)]
pub struct Limits {
    told: Told,
    asked: Millis,
    news: Option<mpsc::Receiver<Told>>,
}

/// One company, and who works with it now.
pub struct Account {
    program: &'static dyn Program,
    limits: Vec<Limit>,
    /// The open sessions, and how many agents work, those of the sessions included.
    open: Vec<Id>,
    working: usize,
    cost: f32,
}

impl Account {
    fn is_idle(&self) -> bool {
        self.open.is_empty() && self.working == 0
    }

    /// What goes on, in a few words.
    fn doing(&self) -> String {
        match (self.open.len(), self.working) {
            (0, 0) => "Nobody works with it".into(),
            (0, n) => format!("{n} working"),
            (open, 0) => format!("{open} open"),
            // Those that a session launched are in the second number and not in the first.
            (open, n) => format!("{open} open, {} working", count(n, "agent", "agents")),
        }
    }
}

fn span(minutes: u64) -> String {
    match minutes {
        WEEK => "week".into(),
        m if m % (24 * HOURS) == 0 => count((m / 24 / HOURS) as usize, "day", "days"),
        m => format!("{} h", (m as f32 / HOURS as f32).round()),
    }
}

/// Why the limit of 5 hours, the first one to be looked for, is not among those that are known.
fn without_short(told: &[Limit], now: Millis, name: &str) -> Option<String> {
    match told.iter().find(|l| l.minutes == 5 * HOURS) {
        Some(l) if l.resets.is_some_and(|at| at <= now) => {
            Some("The 5 hours started again. It says how much is used when a session works.".into())
        }
        Some(_) => None,
        None if told.is_empty() => None,
        None => Some(format!(
            "{name} tells no 5 hour limit for your plan, only this one."
        )),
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
    /// Asks the programs again when it is time, away from the window's thread.
    pub fn look_at_limits(&mut self) {
        if let Some(news) = &self.limits.news {
            match news.try_recv() {
                Ok(found) => {
                    self.limits.news = None;
                    // Without an answer the last one stands until it starts again.
                    self.moved |= !found.is_empty();
                    self.limits.told.extend(found);
                }
                Err(mpsc::TryRecvError::Disconnected) => self.limits.news = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        let looking = matches!(self.overlay, Some(Overlay::Usage));
        let soon = looking || self.crew.uses_account();
        let wait = if soon { SOON } else { LATER };
        if self.is_demo() || now() - self.limits.asked < wait {
            return;
        }
        self.limits.asked = now();
        let (out, news) = mpsc::channel();
        self.limits.news = Some(news);
        std::thread::spawn(move || {
            let ask = |p: &'static dyn Program| Some((p.id(), (now(), p.limits()?)));
            let _ = out.send(programs::all().filter_map(ask).collect());
        });
    }

    /// Whether somebody uses the account of that program.
    fn uses(&self, a: &Agent, program: &'static dyn Program) -> bool {
        !a.is_local && programs::account_of(&a.kind).is_some_and(|p| p.id() == program.id())
    }

    /// What is known of an account. A limit that started again since then is not.
    pub fn limits_of(&self, program: &'static dyn Program) -> Vec<Limit> {
        let mut limits = self.told_limits(program);
        limits.retain(|l| l.resets.is_none_or(|at| at > self.now));
        limits
    }

    /// The last that its program or one of its sessions said.
    fn told_limits(&self, program: &'static dyn Program) -> Vec<Limit> {
        let asked = self.limits.told.get(program.id()).cloned();
        let (at, asked) = asked.unwrap_or_default();
        let agents = self.world.agents.values().filter(|a| self.uses(a, program));
        // The last session that said it.
        let said = agents
            .map(|a| self.world.usage(a.id))
            .filter(|u| u.five_hour_percent.is_some() || u.seven_day_percent.is_some())
            .max_by_key(|u| u.at);
        match said.filter(|u| u.at.is_some_and(|said| said > at)) {
            None => asked,
            Some(u) => {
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
        }
    }

    /// Every company that says something, or that somebody can work with here.
    fn accounts(&self) -> Vec<Account> {
        let standings = &self.now_all.standings;
        let account = |program: &'static dyn Program| {
            let agents = self.world.agents.values().filter(|a| self.uses(a, program));
            let (mut open, mut working, mut cost) = (Vec::new(), 0, 0.);
            for a in agents {
                working += usize::from(standings.get(&a.id) == Some(&Standing::Working));
                if a.parent_id.is_none() && self.is_open(a.id) {
                    open.push(a.id);
                    cost += self.world.usage(a.id).cost_usd.unwrap_or_default();
                }
            }
            Account {
                program,
                limits: self.limits_of(program),
                open,
                working,
                cost,
            }
        };
        programs::all().map(account).collect()
    }

    /// The accounts at the foot of the window. When they do not all fit, only the limit of each
    /// one that ends first.
    /// The accounts with something to tell at the foot of the window.
    pub fn told_accounts(&self) -> Vec<Account> {
        let mut all = self.accounts();
        all.retain(|a| !a.limits.is_empty() || !a.is_idle());
        all
    }

    pub fn draw_limits(
        &self,
        tight: bool,
        wide: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut all = self.told_accounts();
        // How many are open says less than a limit, and the panel tells it too.
        if tight && all.iter().any(|a| !a.limits.is_empty()) {
            all.retain(|a| !a.limits.is_empty());
        }
        if all.is_empty() {
            return None;
        }
        let short = tight || all.len() > if wide { 3 } else { 2 };
        let mut spoken = Vec::new();
        let rows: Vec<_> = all
            .into_iter()
            .map(|a| {
                let name = a.program.account();
                let mut limits = a.limits.clone();
                if short {
                    limits = tightest(&limits).into_iter().collect();
                }
                let quiet = limits.is_empty();
                let words = limits
                    .iter()
                    .map(|l| format!("{:.0} % of the {} limit", l.used, span(l.minutes)))
                    .chain(quiet.then(|| a.doing()));
                spoken.push(format!("{name}: {}", words.collect::<Vec<_>>().join(", ")));
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_color(p.text).child(name))
                    .when(quiet, |d| d.child(a.doing()))
                    .children(limits.into_iter().map(|l| {
                        let near = l.used >= NEAR;
                        let back = l.resets.filter(|_| near && !tight);
                        let color = if near { p.warn } else { p.muted };
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(span(l.minutes))
                            .child(meter(l.used, if short { 28. } else { 40. }, color, p))
                            .child(
                                div()
                                    .when(near, |d| d.text_color(p.text))
                                    .child(format!("{:.0} %", l.used)),
                            )
                            .children(back.map(|at| format!("back {}", self.clock(at))))
                    }))
            })
            .collect();
        Some(
            div()
                .id("usage")
                .named(format!("Usage. {}", spoken.join(". ")), p)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(16.))
                .px(px(8.))
                .h(px(24.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .children(rows)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.look_for_programs();
                    this.overlay = Some(Overlay::Usage);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// Every account, with its limits and who uses it.
    pub fn draw_usage(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let here = |a: &Account| self.installed.contains(&a.program.id());
        let all = self.accounts().into_iter();
        let all = all.filter(|a| here(a) || !a.is_idle() || !a.limits.is_empty());
        let rows: Vec<_> = all.map(|a| self.draw_account(a, &p, cx)).collect();
        div()
            .id("accounts")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(18.))
            .child(Self::sheet_title("Usage"))
            .when(rows.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(8.))
                        .text_color(p.muted)
                        .child("Alibi found none of the programs it knows on this computer."),
                )
            })
            .children(rows)
    }

    fn draw_account(&self, a: Account, p: &Palette, cx: &mut Context<Self>) -> Div {
        let small = |text: String| div().text_size(px(12.)).text_color(p.muted).child(text);
        let limits = a.limits.iter().map(|l| {
            let near = l.used >= NEAR;
            let color = if near { p.warn } else { p.info };
            let back = l
                .resets
                .map(|at| format!("starts again {}", self.clock(at)));
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mt(px(8.))
                .child(div().w(px(44.)).flex_none().child(span(l.minutes)))
                .child(meter(l.used, 130., color, p))
                .child(
                    div()
                        .w(px(44.))
                        .flex_none()
                        .text_right()
                        .child(format!("{:.0} %", l.used)),
                )
                .child(div().flex_1())
                .children(back.map(small))
        });
        let limits: Vec<_> = limits.collect();
        let silent = limits.is_empty().then(|| {
            let where_to = a.program.shows_limits();
            let why = match where_to {
                Some(command) => format!(
                    "It does not tell Alibi how much is used. Write {command} in its terminal to see it."
                ),
                None if a.program.limits_later() => {
                    "It says how much is used once a session works.".into()
                }
                None => "Its limits are those of the models you connected to it.".into(),
            };
            small(why).mt(px(6.))
        });
        let told = self.told_limits(a.program);
        let missing = without_short(&told, self.now, a.program.name());
        let missing = missing.map(|why| small(why).mt(px(6.)));
        // An account with limits is paid by the month, and this would look like a bill.
        let spent = (a.limits.is_empty() && a.cost > 0.)
            .then(|| small(format!("US$ {:.2} in its open sessions", a.cost)).mt(px(4.)));
        let more = a.open.len().saturating_sub(MOST);
        let sessions: Vec<_> = a
            .open
            .iter()
            .take(MOST)
            .filter_map(|id| {
                let agent = self.world.agents.get(id)?;
                let standing = *self.now_all.standings.get(id)?;
                let id = *id;
                Some(
                    div()
                        .id(("of-account", id as u64))
                        .named(format!("Open {}", agent.name), p)
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .h(px(28.))
                        .mx(px(-8.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(standing_mark(standing, p))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(agent.name.clone()),
                        )
                        .children(self.context_ring(id, true, p))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_overlay(window, cx);
                            this.open_session_of(id, window, cx);
                        })),
                )
            })
            .collect();
        div()
            .mt(px(14.))
            .pt(px(14.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(
                        match a.program.account() == a.program.name() {
                            true => a.program.name().to_string(),
                            false => format!("{} ({})", a.program.account(), a.program.name()),
                        },
                    ))
                    .child(small(a.doing())),
            )
            .children(limits)
            .children(silent.or(missing))
            .children(spent)
            .when(!sessions.is_empty(), |d| d.child(div().h(px(6.))))
            .children(sessions)
            .children((more > 0).then(|| small(format!("{more} more"))))
    }

    /// For who chooses which one to start with.
    pub fn limit_note(&self, program: &'static dyn Program, p: &Palette) -> Option<Div> {
        let limit = tightest(&self.limits_of(program))?;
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
                .when(near, |d| d.text_color(p.text))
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

    #[test]
    fn a_missing_limit_of_5_hours_says_why() {
        let limit = |minutes, at| Limit {
            minutes,
            used: 12.,
            resets: Some(at),
        };
        let why = |told: &[Limit]| without_short(told, 100, "Codex");
        assert_eq!(why(&[]), None);
        assert_eq!(why(&[limit(300, 200), limit(WEEK, 900)]), None);
        assert!(why(&[limit(WEEK, 900)]).unwrap().contains("no 5 hour"));
        let again = why(&[limit(300, 90), limit(WEEK, 900)]).unwrap();
        assert!(again.contains("started again"));
    }
}
