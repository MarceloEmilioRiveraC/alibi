//! What the user says about lines of a change. It waits here until the work goes back, all together.

use std::collections::HashSet;
use std::rc::Rc;

use alibi_core::{Task, *};
use gpui_kit::component::input::{Input, InputEvent, InputState, Position};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serde::{Deserialize, Serialize};

use crate::app::Alibi;
use crate::menu::Undo;
use crate::overlay::Draft;
use crate::proof::Line;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// Where in a change: the file, its line if it is still there, and the code.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Spot {
    pub file: String,
    pub number: Option<u32>,
    pub code: String,
    /// Which one, of removed lines that are alike.
    #[serde(default)]
    pub nth: usize,
}

impl Spot {
    fn name(&self) -> String {
        match self.number {
            Some(n) => format!("{}, line {n}", self.file),
            None => format!("{}, a removed line", self.file),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

/// The place of a line of a change, if it has code.
pub fn spot_at(lines: &[Line], at: usize) -> Option<Spot> {
    let line = lines.get(at).filter(|l| l.is_code())?;
    let head = (0..at).rev().find(|i| lines[*i].file().is_some())?;
    let alike = |l: &&Line| l.is_code() && l.number.is_none() && l.code() == line.code();
    Some(Spot {
        file: lines[head].file()?.into(),
        number: line.number,
        code: line.code().into(),
        nth: match line.number {
            Some(_) => 0,
            None => lines[head..at].iter().filter(alike).count(),
        },
    })
}

/// What the agent reads.
pub fn remarks_text(title: &str, all: &[Remark]) -> String {
    let lines: Vec<String> = all.iter().map(as_read).collect();
    format!("About your changes in \"{title}\":\n{}", lines.join("\n"))
}

fn whole(title: &str, note: &str, all: &[Remark]) -> String {
    match (note.is_empty(), all.is_empty()) {
        (_, true) => note.into(),
        (true, _) => remarks_text(title, all),
        _ => format!("{note}\n{}", remarks_text(title, all)),
    }
}

fn as_read(r: &Remark) -> String {
    let code: String = r.at.code.trim().chars().take(120).collect();
    format!("- {} (`{code}`): {}", r.at.name(), r.text)
}

impl Alibi {
    pub fn remark_on(&mut self, task: Id, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.put_remark_aside(cx);
        let old = self.remarks.get(&task).into_iter().flatten();
        let old = old.filter(|r| r.at == at).map(|r| r.text.clone()).next();
        let half = self.drafts.remove(&Draft::Remark(task, at.clone()));
        let old = half.or(old).unwrap_or_default();
        let end = Position::new(0, old.chars().count() as u32);
        let text = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What should change here?")
                .default_value(old)
        });
        text.update(cx, |t, cx| {
            t.focus(window, cx);
            t.set_cursor_position(end, window, cx);
        });
        let heard = cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.keep_remark(window, cx);
            }
        });
        // The box takes room from the page, so the line is brought back into sight.
        self.unfold(task, &at.file);
        if let Some(lines) = self.lay_out(task) {
            let line = (0..lines.len()).find(|i| spot_at(&lines, *i).as_ref() == Some(&at));
            if let Some(line) = line {
                self.page_scroll
                    .scroll_to_item(line, ScrollStrategy::Center);
            }
        }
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
        let text = writing.text.read(cx).value().to_string();
        self.say_of(writing.task, writing.at, text);
        self.keep_words(cx);
        self.take_keys(window, cx);
        cx.notify();
    }

    fn say_of(&mut self, task: Id, at: Spot, text: String) {
        let text = text.trim().to_string();
        let all = self.remarks.entry(task).or_default();
        let place = all.iter().position(|r| r.at == at);
        match (place, text.is_empty()) {
            (Some(i), true) => _ = all.remove(i),
            (Some(i), false) => all[i].text = text,
            (None, true) => {}
            (None, false) => all.push(Remark { at, text }),
        }
    }

    /// Keeps what is half written about a line, if it says something new.
    pub fn put_remark_aside(&mut self, cx: &App) {
        let Some(w) = self.remarking.take() else {
            return;
        };
        let text = w.text.read(cx).value().trim().to_string();
        let mut said = self.remarks.get(&w.task).into_iter().flatten();
        if !text.is_empty() && !said.any(|r| r.at == w.at && r.text == text) {
            self.drafts.insert(Draft::Remark(w.task, w.at), text);
        }
    }

    /// How many comments of a task are half written.
    pub fn half_said(&self, task: Id) -> usize {
        let kept = self.drafts.keys();
        let kept = kept.filter(|d| matches!(d, Draft::Remark(id, _) if *id == task));
        kept.count() + usize::from(self.remarking.as_ref().is_some_and(|w| w.task == task))
    }

    /// When the work goes back, what was half written about its lines goes with it: the user reads
    /// it all once more in the note.
    pub fn keep_half_said(&mut self, cx: &App) {
        self.put_remark_aside(cx);
        let Some(task) = self.task else { return };
        let half = |d: &Draft, _: &mut String| matches!(d, Draft::Remark(id, _) if *id == task);
        let half: Vec<_> = self.drafts.extract_if(half).collect();
        for (draft, text) in half {
            if let Draft::Remark(_, at) = draft {
                self.say_of(task, at, text);
            }
        }
    }

    pub fn is_remarking(&self, window: &Window, cx: &App) -> bool {
        let field = self.remarking.as_ref();
        field.is_some_and(|w| w.text.focus_handle(cx).is_focused(window))
    }

    // ---- with the keyboard

    /// The lines of the change on the page.
    pub fn change_lines(&self) -> Option<Rc<[Line]>> {
        let lines = self.lines.get(&format!("diff {}", self.task?))?;
        Some(lines.clone())
    }

    /// Goes to the change and puts the keyboard on its lines. Already there, writes about the line.
    pub fn comment_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)) else {
            return;
        };
        if self.view != crate::app::View::Review || !self.world.edited(task) {
            return;
        }
        let (id, last) = (task.id, self.world.claims(task.id).len());
        if self.claim != last {
            self.pick_claim(last, cx);
        }
        let spot = self.line.zip(self.change_lines());
        match spot.and_then(|(at, lines)| spot_at(&lines, at)) {
            Some(spot) => self.remark_on(id, spot, window, cx),
            // The page puts it on the first line that changed.
            None => self.line = Some(0),
        }
        cx.notify();
    }

    /// Moves the keyboard over the lines of the change, if it is on them.
    pub fn step_line(&mut self, by: isize) -> bool {
        let Some((at, lines)) = self.line.zip(self.change_lines()) else {
            return false;
        };
        let next = match by > 0 {
            true => (at + 1..lines.len()).find(|i| lines[*i].is_code()),
            false => (0..at).rev().find(|i| lines[*i].is_code()),
        };
        if let Some(next) = next {
            self.line = Some(next);
            self.page_scroll
                .scroll_to_item(next, ScrollStrategy::Center);
        }
        true
    }

    /// Puts the keyboard on the first change, when it was just called to the page.
    pub fn land_on_line(&mut self, lines: &[Line]) {
        if self
            .line
            .is_some_and(|at| lines.get(at).is_none_or(|l| !l.is_code()))
        {
            self.line = lines.iter().position(Line::is_changed);
            if let Some(at) = self.line {
                self.page_scroll.scroll_to_item(at, ScrollStrategy::Center);
            }
        }
    }

    /// What the agent will read: what the user wrote, and the comments as they are now.
    pub fn whole_note(&self, task: &Task, note: &str) -> String {
        let all = self.remarks.get(&task.id).map_or(&[][..], |r| r);
        whole(&task.title, note.trim(), all)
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
                // Of removed lines that are alike, only the one that was meant.
                let exact = spot_at(lines, i);
                if all.iter().any(|r| Some(&r.at) == exact.as_ref()) {
                    at.insert(i);
                }
            }
        }
        at.into()
    }

    /// What was said about the lines of a change, each with a way to take it away.
    pub fn remark_rows(
        &self,
        task: Id,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let all = self.remarks.get(&task).map_or(&[][..], |r| r);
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
                        .id((place, i))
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
                                let gone = all.remove(i);
                                this.did(Undo::Unsaid(task, gone));
                                this.keep_words(cx);
                            }
                            cx.notify();
                        })),
                )
        });
        let half = self.drafts.iter().filter_map(|(draft, text)| match draft {
            Draft::Remark(id, at) if *id == task => Some((at.name(), text.clone())),
            _ => None,
        });
        let half = half.map(|(at, text)| {
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .py(px(4.))
                .child(icon("note", 13., p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(p.muted).child(text))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(format!("{at}, not finished")),
                        ),
                )
        });
        div()
            .id((place, 999_usize))
            .max_h(px(190.))
            .overflow_y_scroll()
            .children(rows)
            .children(half)
    }

    /// Under a change: where to write, and what is already written.
    pub fn draw_remarks(&self, task: Id, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let all = self.remarks.get(&task).map_or(&[][..], |r| r);
        let writing = self.remarking.as_ref().filter(|w| w.task == task);
        let old = writing.is_some_and(|w| all.iter().any(|r| r.at == w.at));
        let half = self.half_said(task) - usize::from(writing.is_some());
        let key = crate::keys::hint("comment");
        // While the note is open, they are listed in it.
        let listed = self.is_writing() && !self.note_answers;
        let rows = (!listed).then(|| self.remark_rows(task, "page", cx));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(20.))
            .py(px(10.))
            .border_t_1()
            .border_color(p.line)
            .children(rows)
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
                                    button("keep-remark", "plus", if old { "Save" } else { "Add" }, "Enter", true, &p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.keep_remark(window, cx)
                                        })),
                                ),
                        ),
                ),
                None => d.child(div().text_size(px(12.)).text_color(p.muted).child(
                    match (self.line.is_some(), all.len() + half) {
                        (true, _) => format!("\u{2191} \u{2193} to move, {key} to comment on the line, Esc to leave"),
                        (_, 0) => format!("Click a line to comment on it, or press {key}"),
                        (_, _) if half > 0 => format!(
                            "{} not finished. Everything goes to the agent with \u{201c}Send back\u{201d}, {}",
                            count(half, "comment", "comments"),
                            crate::keys::hint("send_back")
                        ),
                        _ => format!(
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
            nth: 0,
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
        // A comment that was taken away or changed leaves no trace of how it was.
        assert_eq!(
            whole("Cart", "", &all[..1]),
            remarks_text("Cart", &all[..1])
        );
        assert_eq!(whole("Cart", "Go on.", &[]), "Go on.");
        let both = whole("Cart", "Go on.", &all[1..]);
        assert!(both.starts_with("Go on.\nAbout your changes") && !both.contains("Why one?"));
    }
}
