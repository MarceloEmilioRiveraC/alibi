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

/// One mark per step: done, under way, to come.
pub fn steps_bar(steps: &[Step], p: &Palette) -> Div {
    div()
        .flex()
        .w_full()
        .gap(px(3.))
        .children(steps.iter().map(|s| {
            div().flex_1().h(px(3.)).rounded_full().bg(match s.state {
                StepState::Done => p.muted,
                StepState::Doing => p.text,
                StepState::Todo => p.select,
            })
        }))
}

impl Alibi {
    pub fn open_work(&mut self, lead: Id, cx: &mut Context<Self>) {
        self.work = Some(lead);
        self.show(View::Work, cx);
    }

    /// Every agent below this one.
    fn crew_of(&self, lead: Id) -> Vec<&Agent> {
        let mut all: Vec<&Agent> = self.world.children(Some(lead)).collect();
        let mut at = 0;
        while let Some(a) = all.get(at) {
            let below: Vec<&Agent> = self.world.children(Some(a.id)).collect();
            all.extend(below);
            at += 1;
        }
        all
    }

    /// "Step 3 of 6", once there is a plan.
    pub fn progress(&self, agent: Id) -> Option<String> {
        let total = self.world.plan(agent).len();
        (total > 0).then(|| match self.world.current_step(agent) {
            Some((at, _)) => format!("Step {} of {total}", at + 1),
            None => format!("All {total} steps done"),
        })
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
            return state_word(a.state).into();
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

    /// Whether it stopped for something only the user can say.
    pub fn asks(&self, a: &Agent) -> bool {
        a.state == AgentState::NeedsYou || self.world.decision(a.id).is_some()
    }

    /// Everyone who waits for the user, those who are stopped in the middle first.
    pub fn waiting_for_you(&self) -> Vec<&Agent> {
        let mut all = self.world.needs_you();
        let decisions = self.world.agents.values();
        all.extend(decisions.filter(|a| self.world.decision(a.id).is_some()));
        all
    }

    pub fn work_view(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.world.agents.is_empty() {
            return self.welcome(cx).into_any_element();
        }
        match self.work.and_then(|id| self.world.agents.get(&id)) {
            Some(lead) => self.work_page(lead, cx).into_any_element(),
            None => self.all_work(cx).into_any_element(),
        }
    }

    fn all_work(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let counts = self.world.counts();
        let ready = self.world.review_queue().len();
        let title = match counts.working {
            0 => "No agent is working".to_string(),
            n => format!("{} working", count(n, "agent", "agents")),
        };
        let rest: Vec<String> = [
            (self.waiting_for_you().len(), "waiting for you"),
            (ready, "ready to review"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
        let (open, mut earlier): (Vec<&Agent>, Vec<&Agent>) =
            self.world.children(None).partition(|a| self.is_open(a.id));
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
                        .max_w(px(920.))
                        .px(px(28.))
                        .pt(px(18.))
                        .pb(px(24.))
                        .child(page_title(&title))
                        .when(!rest.is_empty(), |d| {
                            d.child(div().text_color(p.muted).child(rest.join(", ")))
                        })
                        .child(div().h(px(14.)))
                        .children(
                            open.iter()
                                .enumerate()
                                .map(|(i, a)| self.work_row(a, i, cx).into_any_element()),
                        )
                        .when(!earlier.is_empty(), |d| {
                            d.child(small_title("Earlier", &p))
                                .children(earlier.iter().map(|a| self.earlier_row(a, cx)))
                        }),
                )
                .overflow_y_scrollbar(),
        )
    }

    fn work_row(
        &self,
        a: &Agent,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        let crew = self.crew_of(id);
        let of = |state: fn(AgentState) -> bool| crew.iter().filter(|w| state(w.state)).count();
        let waiting = of(|s| s == AgentState::NeedsYou);
        let working = of(|s| matches!(s, AgentState::Working | AgentState::Starting));
        let finished = of(|s| !s.is_live());
        let people: Vec<String> = [(working, "working"), (finished, "finished")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        let row = div()
            .id(("work", id as u64))
            .flex()
            .gap(px(12.))
            .mx(px(-12.))
            .px(px(12.))
            .py(px(14.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().pt(px(4.)).child(state_mark(a.state, &p)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(p.muted)
                                    .child(self.progress(id).unwrap_or_default()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .when(self.asks(a), |d| d.text_color(p.warn))
                            .child(self.doing_now(a)),
                    )
                    .when(!self.world.plan(id).is_empty(), |d| {
                        d.child(div().py(px(9.)).child(steps_bar(self.world.plan(id), &p)))
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .when(waiting > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(p.warn)
                                        .child(format!("{waiting} waiting for you")),
                                )
                            })
                            .children(people)
                            .child(div().flex_1())
                            .child(lasted(a.ended_at.unwrap_or(self.now) - a.started_at)),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)));
        arrive(row, ("work-in", id as u64), index, point(px(0.), px(12.)))
    }

    fn earlier_row(&self, a: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        div()
            .id(("earlier", id as u64))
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
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)))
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
                                    ),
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
                        .when_some(self.world.question(id), |d, asked| {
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
            StepState::Doing => {
                let seen = self.world.events(lead).last().map_or(lead, |e| e.id);
                pulse(("step-now", seen as u64).into(), p.text, p.info).into_any_element()
            }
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
                    AgentState::NeedsYou => p.warn,
                    AgentState::Failed => p.bad,
                    _ => p.muted,
                },
            ),
        };
        let plan = self.world.plan(id);
        div()
            .id(("worker", id as u64))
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
            }))
    }
}
