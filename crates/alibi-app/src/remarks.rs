//! What the user says about lines of a change. It waits here until the work goes back, all together.

use std::collections::HashSet;
use std::rc::Rc;

use alibi_core::{Task, *};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::proof::Line;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// Where in a change: the file, its line if it is still there, and the code.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub file: String,
    pub number: Option<u32>,
    pub code: String,
}

impl Spot {
    fn name(&self) -> String {
        match self.number {
            Some(n) => format!("{}, line {n}", self.file),
            None => format!("{}, a removed line", self.file),
        }
    }
}

pub struct Remark {
    pub at: Spot,
    pub text: String,
}

/// The line that is being written about.
pub struct Writing {
    task: Id,
    at: Spot,
    text: Entity<InputState>,
    _heard: Subscription,
}

/// What the agent reads.
pub fn remarks_text(title: &str, all: &[Remark]) -> String {
    let lines: Vec<String> = all.iter().map(as_read).collect();
    format!("About your changes in \"{title}\":\n{}", lines.join("\n"))
}

fn as_read(r: &Remark) -> String {
    let code: String = r.at.code.trim().chars().take(120).collect();
    format!("- {} (`{code}`): {}", r.at.name(), r.text)
}

impl Alibi {
    pub fn remark_on(&mut self, task: Id, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.remarks.get(&task).into_iter().flatten();
        let old = old.filter(|r| r.at == at).map(|r| r.text.clone()).next();
        let text = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What should change here?")
                .default_value(old.unwrap_or_default())
        });
        text.update(cx, |t, cx| t.focus(window, cx));
        let heard = cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.keep_remark(window, cx);
            }
        });
        self.remarking = Some(Writing {
            task,
            at,
            text,
            _heard: heard,
        });
        cx.notify();
    }

    fn keep_remark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(writing) = self.remarking.take() else {
            return;
        };
        let text = writing.text.read(cx).value().trim().to_string();
        let all = self.remarks.entry(writing.task).or_default();
        all.retain(|r| r.at != writing.at);
        if !text.is_empty() {
            all.push(Remark {
                at: writing.at,
                text,
            });
        }
        self.take_keys(window, cx);
        cx.notify();
    }

    /// The remarks that are not in the note yet, for the end of it.
    pub fn with_remarks(&self, task: &Task, mut note: String) -> String {
        let all = self.remarks.get(&task.id).map_or(&[][..], |r| r);
        if note.trim().is_empty() && !all.is_empty() {
            return remarks_text(&task.title, all);
        }
        let new: Vec<String> = all
            .iter()
            .map(as_read)
            .filter(|l| !note.contains(l))
            .collect();
        if !new.is_empty() {
            note = format!(
                "{}\nAbout your changes:\n{}",
                note.trim_end(),
                new.join("\n")
            );
        }
        note
    }

    /// Which lines of the page have a remark.
    pub fn remarked(&self, task: Id, lines: &[Line]) -> Rc<HashSet<usize>> {
        let Some(all) = self.remarks.get(&task).filter(|all| !all.is_empty()) else {
            return Rc::default();
        };
        let mut at = HashSet::new();
        let mut file = "";
        for (i, line) in lines.iter().enumerate() {
            if let Some(name) = line.file() {
                file = name;
            }
            let same = |r: &Remark| {
                r.at.file == file && r.at.number == line.number && r.at.code == line.code()
            };
            if line.is_code() && all.iter().any(same) {
                at.insert(i);
            }
        }
        at.into()
    }

    /// Under a change: where to write, and what is already written.
    pub fn draw_remarks(&self, task: Id, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let all = self.remarks.get(&task).map_or(&[][..], |r| r);
        let writing = self.remarking.as_ref().filter(|w| w.task == task);
        let rows = all.iter().enumerate().map(|(i, r)| {
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .py(px(4.))
                .child(icon("note", 13., p.info))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().child(r.text.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(r.at.name()),
                        ),
                )
                .child(
                    div()
                        .id(("forget-remark", i))
                        .named("Remove this comment", &p)
                        .p(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon("close", 12., p.muted))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(all) = this.remarks.get_mut(&task)
                                && i < all.len()
                            {
                                all.remove(i);
                            }
                            cx.notify();
                        })),
                )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(20.))
            .py(px(10.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .id("remarks")
                    .max_h(px(190.))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .map(|d| match writing {
                Some(w) => d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .pt(px(4.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(w.at.name()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().child(Input::new(&w.text)))
                                .child(
                                    button("keep-remark", "plus", "Add", "Enter", true, &p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.keep_remark(window, cx)
                                        })),
                                ),
                        ),
                ),
                None => d.child(div().text_size(px(12.)).text_color(p.muted).child(
                    match all.is_empty() {
                        true => "Click a line to say something about it".to_string(),
                        false => format!(
                            "They go to the agent with \u{201c}Send back\u{201d}, {}",
                            crate::keys::hint("send_back")
                        ),
                    },
                )),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_agent_reads_where_and_what() {
        let at = |number| Spot {
            file: "src/a.ts".into(),
            number,
            code: "  let a = 1".into(),
        };
        let all = [(Some(4), "Why one?"), (None, "Keep it")].map(|(n, text)| Remark {
            at: at(n),
            text: text.into(),
        });
        assert_eq!(
            remarks_text("Cart", &all),
            "About your changes in \"Cart\":\n- src/a.ts, line 4 (`let a = 1`): Why one?\n\
             - src/a.ts, a removed line (`let a = 1`): Keep it"
        );
    }
}
