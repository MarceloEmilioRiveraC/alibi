//! One picture of who talks to whom, for whoever opens Alibi and wonders where to begin.

use alibi_core::Standing;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::sidebar::standing_mark;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

const STEPS: [(&[&str], &str, &str); 4] = [
    (
        &["You"],
        "You talk to one agent",
        "In its own terminal, with everything its program can do, or to a local model from its page.",
    ),
    (
        &["The lead"],
        "It makes the plan and hands out work",
        "Ask in plain words: \"use workers for this\". Work shows the step it is on.",
    ),
    (
        &["Worker", "Worker", "Local"],
        "Each worker has its own copy of the project",
        "They do not get in each other's way. Open any of them to see what it does, or to write to it.",
    ),
    (
        &["The result"],
        "You look at the result",
        "What works, what is missing, a recording, and one question if it needs you. Then you accept it.",
    ),
];

/// The marks beside every session and agent.
const MARKS: [(Standing, &str); 6] = [
    (Standing::Asks, "It needs you"),
    (Standing::Working, "It is working"),
    (Standing::Proven, "Finished and proven"),
    (Standing::Unproven, "Finished, without evidence"),
    (Standing::Failed, "Something failed"),
    (Standing::Quiet, "Nothing to do"),
];

impl Alibi {
    pub fn draw_how(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let last = STEPS.len() - 1;
        div()
            .p(px(24.))
            .child(
                div()
                    .mb(px(20.))
                    .font_family(DISPLAY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(20.))
                    .child("How it works"),
            )
            .children(
                STEPS
                    .into_iter()
                    .enumerate()
                    .map(|(i, (who, title, text))| {
                        let boxes = who.iter().map(|name| {
                            div()
                                .flex_1()
                                .py(px(6.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(if i == 0 || i == last { p.text } else { p.line })
                                .bg(p.sheet)
                                .text_size(px(12.))
                                .text_center()
                                .child(name.to_string())
                        });
                        div()
                            .flex()
                            .gap(px(22.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .flex_none()
                                    .w(px(180.))
                                    .child(div().flex().w_full().gap(px(6.)).children(boxes))
                                    .when(i < last, |d| {
                                        d.child(div().flex_1().w(px(1.)).min_h(px(18.)).bg(p.line))
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .when(i < last, |d| d.pb(px(22.)))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(title),
                                    )
                                    .child(div().text_color(p.muted).child(text)),
                            )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(20.))
                    .gap_y(px(8.))
                    .mt(px(24.))
                    .pt(px(16.))
                    .border_t_1()
                    .border_color(p.line)
                    .children(MARKS.map(|(standing, text)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(standing_mark(standing, &p))
                            .child(text)
                    })),
            )
            .child(
                div().flex().justify_end().mt(px(22.)).child(
                    button("understood", "close", "Close", "Esc", false, &p).on_click(
                        cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                    ),
                ),
            )
    }
}
