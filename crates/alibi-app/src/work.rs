//! Every piece of work and how far along it is: the plan of whoever leads it, and under each step
//! the agents that were sent to do it.

use alibi_core::{Task, *};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::state_mark;
use crate::app::{Alibi, View};
use crate::motion::*;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// Sessions of other days shown under the open ones.
const EARLIER: usize = 12;
/// Finished work with a problem that gets a row of its own.
const TROUBLED: usize = 4;

/// One mark per step: done, under way, to come.
pub fn steps_bar(steps: &[Step], p: &Palette) -> Div {
    div()
        .flex()
        .w_full()
        .gap(px(3.))
        .children(steps.iter().map(|s| {
            div().flex_1().h(px(4.)).rounded_full().bg(match s.state {
                StepState::Done => p.muted,
                StepState::Doing => p.text,
                StepState::Todo => p.muted.opacity(0.35),
            })
        }))
}

impl Alibi {
    pub fn open_work(&mut self, lead: Id, cx: &mut Context<Self>) {
        self.work = Some(lead);
        self.show(View::Work, cx);
    }

    /// "Step 3 of 6", once there is a plan.
    pub fn progress(&self, agent: Id) -> Option<String> {
        let total = self.world.plan(agent).len();
        (total > 0).then(|| match self.world.current_step(agent) {
            Some((at, _)) => format!("Step {} of {total}", at + 1),
            None => format!("All {total} steps done"),
        })
    }

    /// Whether it took a step just now.
    pub fn is_fresh(&self, agent: Id) -> bool {
        let last = self.world.events(agent).last();
        last.is_some_and(|e| self.now - e.at < FRESH)
    }

    /// What an agent is on, in one line: what it asks, its step, or the last thing it did.
    pub fn doing_now(&self, a: &Agent) -> String {
        if a.state == AgentState::NeedsYou {
            let asked = self.world.question(a.id);
            return asked.unwrap_or("Waiting for your answer").into();
        }
        if let Some(choice) = self.world.decision(a.id) {
            return choice.text.clone();
        }
        if !a.state.is_live() {
            let result = self.world.result(a.id).filter(|t| t.reviewed_at.is_none());
            return match result.map(|t| self.world.verdict(t)) {
                Some(verdict) => verdict_word(verdict).into(),
                None => match a.ended_at {
                    Some(at) => format!("{} {}", state_word(a.state), ago(at, self.now)),
                    None => state_word(a.state).into(),
                },
            };
        }
        if self.crew.is_in_line(a.id) {
            return "Waiting for its turn".into();
        }
        if let Some((_, step)) = self.world.current_step(a.id) {
            return step.text.clone();
        }
        let last = self.world.events(a.id).last();
        last.map_or_else(
            || state_word(a.state).into(),
            |e| self.short_path(&e.summary),
        )
    }

    /// Everyone who waits for the user, those who are stopped in the middle first.
    pub fn waiting_for_you(&self) -> Vec<&Agent> {
        let mut all = self.world.needs_you();
        let decisions = self.world.agents.values();
        all.extend(decisions.filter(|a| self.world.decision(a.id).is_some()));
        all
    }

    pub fn work_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        if self.world.agents.is_empty() {
            return self.welcome(cx).into_any_element();
        }
        if let Some(lead) = self.work.and_then(|id| self.world.agents.get(&id)) {
            return self.work_page(lead, cx).into_any_element();
        }
        let leads = self.world.children(None).map(|a| a.id);
        let open: Vec<Id> = leads.filter(|id| self.is_open(*id)).collect();
        self.fetch_pictures(&open, window, cx);
        let narrow = window.viewport_size().width < px(1120.);
        self.all_work(&open, narrow, cx).into_any_element()
    }

    fn all_work(
        &self,
        open: &[Id],
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let waiting: Vec<Id> = self.waiting_for_you().iter().map(|a| a.id).collect();
        let working = self.world.counts().working;
        // Who needs the user is in the sidebar and right under this, so the title tells the rest.
        let title = match (waiting.len(), working) {
            (0, 0) => "No agent is working".to_string(),
            (_, n) if n > 0 => format!("{} working", count(n, "agent", "agents")),
            (1, _) => "1 needs you".to_string(),
            (n, _) => format!("{n} need you"),
        };
        let earlier = self.world.children(None).filter(|a| !open.contains(&a.id));
        let mut earlier: Vec<&Agent> = earlier.collect();
        let open: Vec<&Agent> = open
            .iter()
            .filter_map(|id| self.world.agents.get(id))
            .collect();
        let mut places: Vec<&str> = Vec::new();
        for a in open.iter().rev() {
            let project = self.world.projects.get(&a.project_id);
            if let Some(name) = project.map(|p| p.name.as_str())
                && !places.contains(&name)
            {
                places.push(name);
            }
        }
        earlier.reverse();
        earlier.truncate(EARLIER);

        div().size_full().child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div()
                        .w_full()
                        .max_w(px(1180.))
                        .px(px(28.))
                        .pt(px(18.))
                        .pb(px(24.))
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .justify_between()
                                .gap(px(16.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .child(page_title(&title))
                                        .child(self.standing_line(&places.join(", "), cx)),
                                )
                                // The colours of the threads, while there are threads to read.
                                .when(self.shows_threads(&open) && !narrow, |d| {
                                    d.child(self.legend(cx))
                                }),
                        )
                        .children(self.who_waits(&waiting, cx))
                        .child(self.woven(&open, narrow, cx))
                        .children(self.elsewhere(cx))
                        .when(!earlier.is_empty(), |d| {
                            d.child(div().h(px(18.)))
                                .child(small_title("Earlier", &p))
                                .children(earlier.iter().map(|a| self.earlier_row(a, cx)))
                        }),
                )
                .overflow_y_scrollbar(),
        )
    }

    /// How the finished work stands: "1 failed", "4 proven". Each one opens the first like it.
    /// What has a row of its own below is not counted here too.
    fn standing_line(&self, places: &str, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let queue = self.world.review_queue();
        // What failed or is in doubt has work left. What is proven only waits to be accepted.
        let kinds = [
            (Verdict::Failed, "failed"),
            (Verdict::Unproven, "without evidence"),
            (Verdict::Outdated, "out of date"),
            (Verdict::Proven, "proven"),
        ];
        let rows = queue.iter().filter(|(_, v)| *v != Verdict::Proven).count() <= TROUBLED;
        let kinds = kinds.into_iter();
        let kinds = kinds.filter(|(kind, _)| !rows || *kind == Verdict::Proven);
        let results = kinds.filter_map(|(kind, words)| {
            let mut like = queue.iter().filter(|(_, v)| *v == kind);
            let first = like.next()?.0.id;
            let text = format!("{} {words}", like.count() + 1);
            let chip = div()
                .id(words)
                .named(text.clone(), &p)
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .text_color(if kind == Verdict::Proven {
                    p.muted
                } else {
                    p.text
                })
                .hover(|s| s.text_color(p.text).underline())
                .child(verdict_icon(kind, 14., &p))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| this.open_task(first, cx)));
            Some(chip)
        });
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(18.))
            .gap_y(px(4.))
            .mt(px(3.))
            .when(!places.is_empty(), |d| {
                d.child(div().text_color(p.muted).child(places.to_string()))
            })
            .children(results)
    }

    /// Finished work that failed or shows nothing: the next thing the user has to do something about.
    fn in_trouble(&self, first: bool, cx: &mut Context<Self>) -> Vec<Div> {
        let p = palette(cx);
        let queue = self.world.review_queue();
        // Who asks about it has a row already.
        let all = queue
            .iter()
            .filter(|(t, v)| *v != Verdict::Proven && self.world.decision(t.agent_id).is_none());
        all.take(TROUBLED)
            .enumerate()
            .map(|(i, (task, verdict))| {
                let id = task.id;
                let text = crate::review::sentence(&self.world, task);
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(9.))
                    .when(i > 0 || !first, |d| d.border_t_1().border_color(p.line))
                    .child(verdict_icon(*verdict, 16., &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(task.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(text),
                            ),
                    )
                    .child(
                        button(("look", id as u64), "right", "Review", "", false, &p)
                            .on_click(cx.listener(move |this, _, _, cx| this.open_task(id, cx))),
                    )
            })
            .collect()
    }

    /// Everyone who stopped for the user, before anything else, each with the way to answer. Then
    /// the work that is not right.
    fn who_waits(&self, waiting: &[Id], cx: &mut Context<Self>) -> Option<Div> {
        const MOST: usize = 4;
        let p = palette(cx);
        let rows = waiting.iter().take(MOST).enumerate().filter_map(|(i, id)| {
            let (id, a) = (*id, self.world.agents.get(id)?);
            let boss = a.parent_id.and_then(|b| self.world.agents.get(&b));
            let decides = self.world.decision(id);
            let best = decides.and_then(|q| q.options.get(q.pick));
            let ask = self.ask_of(id).filter(|_| decides.is_none());
            let quick = ask
                .as_ref()
                .and_then(|ask| self.quick_reply(ask, i == 0, cx));
            let whole = ask.as_ref().and_then(|ask| self.asked_whole(ask, &p));
            // What is said yes to here has to be read here.
            let title = match &ask {
                Some(ask) if whole.is_some() => match &ask.wants {
                    alibi_agents::Wants::Tool { tool, .. } => format!("Allow {tool}?"),
                    alibi_agents::Wants::Answers(all) => all[0].question.clone(),
                    alibi_agents::Wants::Plan(_) => self.doing_now(a),
                },
                _ => self.doing_now(a),
            };
            let answers = quick.is_some();
            let row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(9.))
                .when(i > 0, |d| d.border_t_1().border_color(p.line))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .flex_1()
                        .min_w(px(if answers { 288. } else { 0. }))
                        .child(icon("question", 16., p.warn))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .when(!answers, |d| d.truncate())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .children(whole)
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .child(match (boss, best) {
                                            (_, Some(best)) => {
                                                format!(
                                                    "{}, recommends: {}",
                                                    a.name,
                                                    best.label.to_lowercase()
                                                )
                                            }
                                            (Some(boss), _) => {
                                                format!("{}, for {}", a.name, boss.name)
                                            }
                                            _ => a.name.clone(),
                                        }),
                                ),
                        ),
                )
                .children(quick)
                .when(!answers, |d| {
                    let label = match &ask {
                        _ if decides.is_some() => "Decide",
                        Some(_) => "Read it and answer",
                        None => "Answer",
                    };
                    d.child(
                        button(("answer", id as u64), "back", label, "", i == 0, &p).on_click(
                            cx.listener(move |this, _, window, cx| this.answer(id, window, cx)),
                        ),
                    )
                })
                .when(answers, |d| {
                    d.child(
                        icon_button(("more", id as u64), "right", "Everything about it", &p)
                            .on_click(
                                cx.listener(move |this, _, window, cx| this.answer(id, window, cx)),
                            ),
                    )
                });
            Some(row)
        });
        let mut rows: Vec<Div> = rows.collect();
        let more = waiting.len().saturating_sub(MOST);
        if more == 0 {
            rows.extend(self.in_trouble(rows.is_empty(), cx));
        }
        (!rows.is_empty()).then(|| {
            div()
                .mt(px(18.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.line)
                .bg(p.hover.opacity(0.5))
                .children(rows)
                .when(more > 0, |d| {
                    d.child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(p.line)
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(format!("{more} more. Press N to go through all of them.")),
                    )
                })
        })
    }

    fn earlier_row(&self, a: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        let row = div()
            .id(("earlier", id as u64))
            .named(a.name.clone(), &p)
            .flex()
            .justify_between()
            .mx(px(-12.))
            .px(px(12.))
            .py(px(7.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().min_w_0().truncate().child(a.name.clone()))
            .child(
                div()
                    .flex_none()
                    .text_color(p.muted)
                    .child(ago(a.ended_at.unwrap_or(a.started_at), self.now)),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)));
        in_sight(row)
    }

    /// One piece of work: its plan from top to bottom, and who is on each step.
    fn work_page(&self, lead: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = lead.id;
        let plan = self.world.plan(id);
        let direct: Vec<&Agent> = self.world.children(Some(id)).collect();
        let on = |step: Option<usize>| -> Vec<&Agent> {
            let own = direct.iter().filter(|w| self.world.step_served(w) == step);
            own.copied().collect()
        };
        let closed = self.session_of(id).is_none() && !self.is_demo();
        let about = [
            Some(who(lead)),
            Some(lasted(lead.ended_at.unwrap_or(self.now) - lead.started_at)),
            self.progress(id).map(|p| p.to_lowercase()),
        ];
        let loose = on(None);

        div().size_full().child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div()
                        .w_full()
                        .max_w(px(920.))
                        .px(px(28.))
                        .pt(px(18.))
                        .pb(px(24.))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .justify_between()
                                .gap(px(16.))
                                .child(
                                    div().min_w_0().child(page_title(&lead.name)).child(
                                        div().text_color(p.muted).child(
                                            about
                                                .into_iter()
                                                .flatten()
                                                .collect::<Vec<_>>()
                                                .join(", "),
                                        ),
                                    )
                                    .children(self.spent(id, &p))
                                    .children(self.pull_chip(id, "pull-work", cx).map(|c| {
                                        div().flex().ml(px(-7.)).mt(px(6.)).child(c)
                                    })),
                                )
                                .child(if self.is_worker(id) {
                                    button("write", "back", "Write to it", "", false, &p).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.open_session_of(id, window, cx);
                                            this.write_to(id, window, cx);
                                        }),
                                    )
                                } else if closed {
                                    button("resume", "again", "Continue", "", false, &p).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.resume(id, None, window, cx)
                                        }),
                                    )
                                } else {
                                    button("terminal", "terminal", "Open the session", "", false, &p)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_session_of(id, window, cx)
                                        }))
                                }),
                        )
                        .when_some(self.ask_of(id), |d, ask| d.child(self.ask_box(&ask, cx)))
                        .when_some(self.world.question(id).filter(|_| self.ask_of(id).is_none()), |d, asked| {
                            d.child(
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .mt(px(16.))
                                    .p(px(14.))
                                    .rounded(px(8.))
                                    .bg(p.hover)
                                    .child(div().pt(px(2.)).child(icon("question", 15., p.warn)))
                                    .child(asked.to_string()),
                            )
                        })
                        .children(self.result_card(lead, cx))
                        .child(div().h(px(20.)))
                        .when(plan.is_empty(), |d| {
                            d.child(div().pb(px(6.)).text_color(p.muted).child(
                                "It has not written down its steps, so here is only who works on it.",
                            ))
                        })
                        .children(plan.iter().enumerate().map(|(i, step)| {
                            let last = i + 1 == plan.len();
                            self.step_row(id, i, step, last, on(Some(i)), cx)
                        }))
                        .when(!loose.is_empty() && !plan.is_empty(), |d| {
                            d.child(small_title("Outside the plan", &p))
                        })
                        .children(loose.into_iter().map(|w| self.worker_row(w, cx))),
                )
                .overflow_y_scrollbar(),
        )
    }

    /// When it is done, how it ended comes before how it got there.
    fn result_card(&self, lead: &Agent, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let task = self.world.result(lead.id)?;
        let (id, verdict) = (task.id, self.world.verdict(task));
        let claims = self.world.claims(id).iter();
        let shown: Vec<&Evidence> = claims.flat_map(|c| self.world.evidence(c.id)).collect();
        let of = |kind| shown.iter().filter(|e| e.kind == kind).count();
        let (films, shots) = (of(EvidenceKind::Recording), of(EvidenceKind::Screenshot));
        let what: Vec<String> = [
            (films, "recording", "recordings"),
            (shots, "picture", "pictures"),
            (shown.len() - films - shots, "check", "checks"),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| count(n, one, many))
        .collect();
        let detail = match what.is_empty() {
            true => "Nothing was run or shown".to_string(),
            false => what.join(", "),
        };
        Some(
            div()
                .mt(px(18.))
                .p(px(18.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.line)
                .children(self.asks_card(task, cx).map(|card| card.mb(px(16.))))
                .children(self.report_card(task, cx).map(|card| card.mb(px(16.))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(verdict_icon(verdict, 16., &p))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(verdict_word(verdict))
                                .child(div().text_color(p.muted).child(detail)),
                        )
                        .child(
                            button("evidence", "seal", "See the evidence", "", true, &p).on_click(
                                cx.listener(move |this, _, _, cx| this.open_task(id, cx)),
                            ),
                        ),
                ),
        )
    }

    fn step_row(
        &self,
        lead: Id,
        index: usize,
        step: &Step,
        last: bool,
        workers: Vec<&Agent>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let mark = match step.state {
            StepState::Done => icon("seal", 14., p.muted).into_any_element(),
            StepState::Todo => icon("ring", 14., p.muted.opacity(0.5)).into_any_element(),
            StepState::Doing => pulse(self.is_fresh(lead), p.text, p.info).into_any_element(),
        };
        let time = match (step.started_at, step.ended_at) {
            (Some(from), Some(to)) => lasted(to - from),
            (Some(from), None) => lasted(self.now - from),
            _ => String::new(),
        };
        let row = div()
            .flex()
            .gap(px(12.))
            .child(
                // The rail that joins one step to the next.
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(16.))
                    .pt(px(3.))
                    .child(mark)
                    .when(!last, |d| {
                        d.child(div().flex_1().w(px(1.)).my(px(4.)).bg(p.line))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pb(px(if last { 4. } else { 16. }))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .text_size(px(14.))
                            .child(
                                div()
                                    .min_w_0()
                                    .when(step.state != StepState::Doing, |d| d.text_color(p.muted))
                                    .when(step.state == StepState::Doing, |d| {
                                        d.font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .child(step.text.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(time),
                            ),
                    )
                    .when(!workers.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(4.))
                                .children(workers.into_iter().map(|w| self.worker_row(w, cx))),
                        )
                    }),
            );
        arrive(
            row,
            ("step", (lead as u64) << 8 | index as u64),
            index,
            point(px(0.), px(10.)),
        )
    }

    /// The task of an agent that waits for a verdict, if there is one.
    fn to_review(&self, agent: Id) -> Option<(&Task, Verdict)> {
        if !self.now_all.standing(agent).is_pending() {
            return None;
        }
        let mut queue = self.world.review_queue().into_iter();
        queue.find(|(t, _)| t.agent_id == agent)
    }

    fn worker_row(&self, a: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        let ready = self.to_review(id).map(|(t, v)| (t.id, v));
        let (mark, doing, color) = match ready {
            Some((_, v)) => (
                verdict_icon(v, 14., &p).into_any_element(),
                verdict_word(v).to_string(),
                p.words(v),
            ),
            None => (
                state_mark(a.state, &p),
                self.doing_now(a),
                match a.state {
                    AgentState::NeedsYou | AgentState::Failed => p.text,
                    _ => p.muted,
                },
            ),
        };
        let plan = self.world.plan(id);
        let row = div()
            .id(("worker", id as u64))
            .named(format!("{}, {doing}", a.name), &p)
            .flex()
            .items_center()
            .gap(px(10.))
            .mx(px(-8.))
            .px(px(8.))
            .h(px(32.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(mark)
            .child(
                div()
                    .w(px(230.))
                    .flex_none()
                    .truncate()
                    .child(a.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(doing),
            )
            .when(a.state.is_live() && !plan.is_empty(), |d| {
                d.child(div().w(px(64.)).flex_none().child(steps_bar(plan, &p)))
            })
            .on_click(cx.listener(move |this, _, window, cx| match ready {
                Some((task, _)) => this.open_task(task, cx),
                None => this.open_session_of(id, window, cx),
            }));
        in_sight(row)
    }
}
