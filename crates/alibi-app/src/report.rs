//! What is left when the work is done: a few points, and the one decision the agent needs.

use alibi_core::{Task, *};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::motion::Key;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

impl Alibi {
    pub fn report_card(&self, task: &Task, cx: &App) -> Option<Div> {
        let p = palette(cx);
        let report = self.world.report(task.id)?;
        let part = |title: &'static str, mark: &'static str, points: &[String]| {
            (!points.is_empty()).then(|| {
                spoken(title, format!("{title}: {}", points.join(". ")))
                    .child(
                        div()
                            .mb(px(3.))
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(title.to_string()),
                    )
                    .children(points.iter().map(|text| {
                        div()
                            .flex()
                            .gap(px(9.))
                            .py(px(2.))
                            .text_size(px(14.))
                            .child(div().pt(px(4.)).child(icon(mark, 12., p.muted)))
                            .child(div().flex_1().min_w_0().child(text.clone()))
                    }))
            })
        };
        let done = match report.by_alibi {
            true => "In its own words",
            false => "What works now",
        };
        let parts = [
            part(done, "seal", &report.done),
            part("For you to do", "right", &report.yours),
            part("Missing or not checked", "ring", &report.missing),
        ];
        parts.iter().any(Option::is_some).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(parts.into_iter().flatten())
        })
    }

    /// What the agent asks about its finished work. It goes before the work: the answer can
    /// change what there is to accept.
    pub fn asks_card(&self, task: &Task, cx: &mut Context<Self>) -> Option<Div> {
        let choice = self.world.report(task.id)?.question.as_ref()?;
        Some(self.choice_card(task, choice, cx))
    }

    /// The decision, its answers and which one the agent would take.
    fn choice_card(&self, task: &Task, choice: &Choice, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let id = task.id;
        // Going to it leaves the keyboard on the question: choosing takes one more step.
        let box_ = div()
            .p(px(14.))
            .rounded(px(8.))
            .bg(p.hover)
            .track_focus(&self.to_answer);
        if let Some(answer) = &choice.answer {
            return box_
                .child(div().text_color(p.muted).child(choice.text.clone()))
                .child(div().child(format!("Your answer: {answer}")));
        }
        if let Some((answer, _)) = self.unsent.get(&id) {
            return box_
                .child(div().text_color(p.muted).child(choice.text.clone()))
                .child(div().child(format!("Sending your answer: {answer}")));
        }
        let options = choice.options.iter().enumerate().map(|(i, option)| {
            let best = i == choice.pick;
            let label = option.label.clone();
            let edge = if best { p.text } else { p.line };
            Key::new(("option", (id as u64) << 3 | i as u64), p.line)
                .named(format!("{}. {}", option.label, option.why), &p)
                .flex()
                .flex_1()
                .min_w(px(150.))
                .flex_col()
                .p(px(11.))
                .rounded(px(8.))
                .border_1()
                .border_color(edge)
                .bg(p.ground)
                .cursor_pointer()
                .hover(move |s| s.bg(p.select))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(option.label.clone()),
                )
                .child(div().text_color(p.muted).child(option.why.clone()))
                .when(best, |d| {
                    d.child(div().mt(px(6.)).text_size(px(12.)).child("Recommended"))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reply_soon(id, label.clone(), window, cx)
                }))
        });
        box_.child(
            div()
                .flex()
                .gap(px(10.))
                .child(div().pt(px(2.)).child(icon("question", 15., p.warn)))
                .child(
                    spoken("asks", choice.text.clone())
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(choice.text.clone()),
                ),
        )
        .when(!choice.options.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .mt(px(12.))
                    .children(options),
            )
        })
        .child(
            div()
                .id(("other", id as u64))
                .named("Write an answer", &p)
                .mt(px(10.))
                .cursor_pointer()
                .text_color(p.muted)
                .hover(|s| s.text_color(p.text))
                .child(match choice.options.is_empty() {
                    true => "Write an answer",
                    false => "Answer something else",
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_task(id, cx);
                    this.write_answer(window, cx);
                })),
        )
    }
}
