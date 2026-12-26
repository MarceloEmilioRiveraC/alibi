//! What needs you first, then what is ready to review, then who is still working.

use alibi_core::{Task, *};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::motion::*;
use crate::theme::*;
use crate::ui::*;
use crate::work::steps_bar;

impl Alibi {
    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let asking = self.waiting_for_you();
        let queue = self.world.review_queue();
        let leads: Vec<&Agent> = self
            .world
            .children(None)
            .filter(|a| self.is_open(a.id))
            .collect();
        let working = self.world.counts().working;

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(286.))
            .h_full()
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .pb(px(12.))
                        .when(!asking.is_empty(), |s| {
                            s.child(section("Needs you", asking.len(), &p))
                                .children(asking.iter().map(|a| self.question_row(a, cx)))
                        })
                        .child(section("To review", queue.len(), &p))
                        .child(self.places.glide(
                            "queue",
                            div().flex().flex_col(),
                            queue.iter().position(|(t, _)| {
                                self.view == View::Review && self.task == Some(t.id)
                            }),
                            |slab, at| {
                                slab.mx(px(6.))
                                    .w(at.size.width - px(12.))
                                    .h(at.size.height)
                                    .rounded(px(7.))
                                    .bg(p.select)
                            },
                            queue.iter().enumerate().map(|(i, (t, v))| {
                                let row = self.task_row(t, *v, i, cx);
                                // The rows below an accepted one move up into its place.
                                let gap = self.gap.filter(|(at, _)| *at == i);
                                let gap = gap
                                    .zip(self.stamped)
                                    .map(|((_, height), id)| close_gap(("gap", id as u64), height));
                                div()
                                    .flex()
                                    .flex_col()
                                    .children(gap)
                                    .child(row)
                                    .into_any_element()
                            }),
                        ))
                        .when(queue.is_empty(), |s| {
                            s.child(
                                div()
                                    .px(px(14.))
                                    .text_color(p.muted)
                                    .child("Finished work will wait here."),
                            )
                        })
                        .when(!leads.is_empty(), |d| {
                            let (title, total) = match working {
                                0 => ("Sessions", leads.len()),
                                n => ("Working", n),
                            };
                            d.child(section(title, total, &p))
                        })
                        .children(leads.into_iter().map(|a| self.lead_row(a, cx)))
                        .overflow_y_scrollbar(),
                ),
            )
            .child(
                div().flex().flex_none().px(px(12.)).pb(px(8.)).child(
                    div().flex_1().child(
                        button("new", "plus", "New session", "Ctrl N", false, &p)
                            .w_full()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_session(window, cx)),
                            ),
                    ),
                ),
            )
    }

    fn row(id: impl Into<ElementId>, on: bool, p: &Palette) -> Stateful<Div> {
        let hover = p.hover;
        div()
            .id(id)
            .flex()
            .gap(px(10.))
            .mx(px(6.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(!on, |r| r.hover(move |s| s.bg(hover)))
    }

    fn question_row(&self, a: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        let question = self.doing_now(a);
        // A decision is answered beside the result, and a question in the middle of the work.
        let decides = self.world.decision(id).is_some();
        let task = self.world.result(id).map(|t| t.id).filter(|_| decides);
        let leads = a.parent_id.is_none();
        let on = match self.view {
            View::Agents => !decides && self.agent == Some(id),
            View::Work => decides && self.work == Some(id),
            _ => false,
        };
        Self::row(("ask", a.id as u64), on, &p)
            .when(on, |r| r.bg(p.select))
            .child(
                div()
                    .pt(px(2.))
                    .child(knock(icon("question", 15., p.warn), ("knock", id as u64))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().line_clamp(2).child(question))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(a.name.clone()),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| match task {
                Some(_) if leads => this.open_work(id, cx),
                Some(task) => this.open_task(task, cx),
                None => this.open_session_of(id, window, cx),
            }))
    }

    fn task_row(
        &self,
        t: &Task,
        v: Verdict,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = t.id;
        let on = self.view == View::Review && self.task == Some(id);
        let mark = land(
            verdict_icon(v, 15., &p),
            SharedString::from(format!("{id} {}", verdict_name(v))),
            index,
        );
        // The highlight behind it is drawn by the list.
        let row = Self::row(("task", id as u64), on, &p)
            .child(div().pt(px(2.)).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(t.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(div().text_color(p.words(v)).child(verdict_word(v)))
                            .child(ago(t.finished_at.unwrap_or(t.created_at), self.now)),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_task(id, cx)));
        arrive(row, ("task-in", id as u64), index, point(px(-18.), px(0.)))
    }

    /// One session: the step it is on and how many are left.
    fn lead_row(&self, a: &Agent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let id = a.id;
        let on = match self.view {
            View::Work => self.work == Some(id),
            View::Agents => self.terminal == Some(id),
            _ => false,
        };
        let plan = self.world.plan(id);
        let far = self
            .world
            .current_step(id)
            .map_or(plan.len(), |(at, _)| at + 1);
        Self::row(("lead", id as u64), on, &p)
            .flex_col()
            .gap(px(5.))
            .when(on, |r| r.bg(p.select))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(a.name.clone()),
                    )
                    .when(!plan.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(format!("{far} of {}", plan.len())),
                        )
                    }),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(self.doing_now(a)),
            )
            .when(!plan.is_empty(), |d| d.child(steps_bar(plan, &p)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)))
    }
}
