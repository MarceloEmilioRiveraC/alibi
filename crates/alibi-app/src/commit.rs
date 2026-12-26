//! Reviewed work into git: its files, and a message that says what was checked.

use std::collections::BTreeSet;
use std::path::PathBuf;

use alibi_core::{Task, *};
use alibi_evidence::Ready;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::menu::Undo;
use crate::overlay::{Draft, Overlay};
use crate::theme::{MONO, palette, px};
use crate::ui::*;

pub struct Commit {
    task: Id,
    folder: PathBuf,
    message: Entity<TextareaState>,
    /// What Alibi wrote in it.
    made: String,
    /// `None` while git is asked.
    ready: Option<Result<Ready, String>>,
    /// The files that stay out.
    left_out: BTreeSet<String>,
    problem: Option<String>,
    /// When they were told what is wrong with this work, and what. A second press goes on.
    told: Option<(Millis, Vec<String>)>,
    /// They wrote the message before the newest check.
    old: bool,
    _heard: Subscription,
}

/// The title, and under it every claim with what backs it.
fn message(world: &World, task: &Task, rewrote: &[&str]) -> String {
    let mut out = task.title.trim().to_string();
    let (mut checked, mut not) = (Vec::new(), Vec::new());
    for claim in world.claims(task.id) {
        if world.is_look(claim.id) {
            continue;
        }
        let evidence = world.evidence(claim.id).iter();
        let newest = evidence.max_by_key(|e| (e.created_at, e.id));
        let said = newest.map_or("nothing was run", |e| &*e.summary);
        let line = |but: &str| format!("- {} ({said}{but})", claim.text);
        match world.claim_verdict(task, claim.id) {
            Verdict::Proven => checked.push(line("")),
            Verdict::Failed => not.push(format!("- FAILED: {} ({said})", claim.text)),
            Verdict::Outdated => not.push(line(", but the code changed later")),
            Verdict::Unproven => not.push(line("")),
        }
    }
    if !checked.is_empty() {
        out += &format!("\n\nChecked:\n{}", checked.join("\n"));
    }
    // Whoever reads the history has the right to know this too.
    if !not.is_empty() {
        out += &format!("\n\nNot shown to work:\n{}", not.join("\n"));
    }
    if checked.is_empty() && not.is_empty() {
        out += "\n\nNot checked: nothing was run or shown.";
    }
    if !rewrote.is_empty() {
        out += &format!("\n\nTests rewritten: {}", rewrote.join(", "));
    }
    out
}

/// What was written, with the newest checks under it. The other is whether they are missing.
fn renewed(words: String, before: &str, made: &str) -> (String, bool) {
    // The title is one line, and what Alibi adds goes under it.
    let checks = |text: &str| text.find("\n\n").unwrap_or(text.len());
    let (old, new) = (&before[checks(before)..], &made[checks(made)..]);
    if old == new {
        return (words, false);
    }
    match words.strip_suffix(old) {
        Some(own) => (format!("{own}{new}"), false),
        None => (words, true),
    }
}

impl Alibi {
    pub fn open_commit(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        if !self.diffs.contains_key(&id) {
            self.problem = Some("Its changes are still being read. Try again in a moment.".into());
            return cx.notify();
        }
        let files = self.files_of_change(id);
        let files: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        self.leave_sheet(cx);
        let Some(task) = self.world.tasks.get(&id) else {
            return;
        };
        if self.committing.contains(&id) {
            self.problem = Some("git is still committing this work.".into());
            return cx.notify();
        }
        let edited = self.world.edited_files(task);
        let Some(folder) = self.world.agents.get(&task.agent_id).map(|a| a.cwd.clone()) else {
            return;
        };
        let folder = PathBuf::from(folder);
        let diff = self.diffs.get(&id);
        let rewrote = diff.map(|d| d.rewritten_tests()).unwrap_or_default();
        let made = message(&self.world, task, &rewrote);
        let words = self.drafts.remove(&Draft::Commit(id));
        let before = self.drafts.remove(&Draft::Made(id));
        let before = before.unwrap_or_else(|| made.clone());
        let (words, old) = match words {
            Some(words) => renewed(words, &before, &made),
            None => (made.clone(), false),
        };
        let message = cx.new(|cx| TextareaState::new(window, cx).rows(7).default_value(words));
        message.update(cx, |m, cx| m.focus(window, cx));
        let heard = cx.subscribe_in(&message, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = event
            {
                // A key that is held down does not answer anything.
                if std::mem::take(&mut this.let_go) {
                    this.commit(window, cx);
                }
            }
        });
        let demo = self.is_demo().then(|| {
            let words = task.title.to_lowercase().replace(' ', "-");
            let (branch, files) = (format!("alibi/{words}"), files.clone());
            let left = Vec::new();
            Ok(Ready {
                branch,
                files,
                left,
            })
        });
        let asks = demo.is_none();
        self.overlay = Some(Overlay::Commit(Commit {
            task: id,
            folder: folder.clone(),
            message,
            made,
            ready: demo,
            left_out: BTreeSet::new(),
            problem: None,
            told: None,
            old,
            _heard: heard,
        }));
        cx.notify();
        if !asks {
            return;
        }
        let ready =
            cx.background_spawn(async move { alibi_evidence::to_commit(&folder, &files, &edited) });
        cx.spawn(async move |this, cx| {
            let ready = ready.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Overlay::Commit(c)) = &mut this.overlay
                    && c.task == id
                {
                    c.ready = Some(ready);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What was written in it, unless it is what Alibi would write again.
    pub fn keep_commit(&mut self, commit: &Commit, cx: &App) {
        let text = commit.message.read(cx).value().to_string();
        if text != commit.made {
            self.drafts.insert(Draft::Commit(commit.task), text);
            let made = commit.made.clone();
            self.drafts.insert(Draft::Made(commit.task), made);
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let demo = self.is_demo();
        let Some(Overlay::Commit(c)) = &self.overlay else {
            return;
        };
        let doubts = self.commit_doubts(c);
        let doubts: Vec<String> = doubts.into_iter().map(|(_, text)| text).collect();
        let Some(Overlay::Commit(c)) = &mut self.overlay else {
            return;
        };
        let Some(Ok(ready)) = c
            .ready
            .as_ref()
            .filter(|_| !self.committing.contains(&c.task))
        else {
            return;
        };
        let chosen = ready.files.iter().filter(|f| !c.left_out.contains(*f));
        let files: Vec<String> = chosen.cloned().collect();
        let message = c.message.read(cx).value().trim().to_string();
        c.problem = match (message.is_empty(), files.is_empty()) {
            (true, _) => Some("Say what the commit is about.".into()),
            (_, true) => Some("Choose at least one file.".into()),
            // Two presses in a hurry are one, and what is wrong can change between them.
            _ if !doubts.is_empty()
                && (c.told.as_ref())
                    .is_none_or(|(at, what)| now() - at < 300 || *what != doubts) =>
            {
                if c.told.as_ref().is_none_or(|(_, what)| *what != doubts) {
                    c.told = Some((now(), doubts));
                }
                Some("Press Commit again to commit it like this.".into())
            }
            _ if demo => Some("This is the demo, so there is no git behind it.".into()),
            _ => None,
        };
        if c.problem.is_some() {
            return cx.notify();
        }
        self.committing.insert(c.task);
        cx.notify();
        let (id, folder, branch) = (c.task, c.folder.clone(), ready.branch.clone());
        let total = count(files.len(), "file", "files");
        let done = cx.background_spawn(async move {
            // The hooks of the project run, as with any commit.
            alibi_evidence::commit(&folder, &files, &message)
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.committing.remove(&id);
                let open = match &mut this.overlay {
                    Some(Overlay::Commit(c)) if c.task == id => Some(c),
                    _ => None,
                };
                match (done, open) {
                    (Ok(name), open) => {
                        if open.is_some() {
                            this.overlay = None;
                            this.take_keys(window, cx);
                        }
                        this.drafts.remove(&Draft::Commit(id));
                        this.drafts.remove(&Draft::Made(id));
                        let place = match branch.is_empty() {
                            true => String::new(),
                            false => format!(" on {branch}"),
                        };
                        this.did(Undo::Said(format!("Committed {total} as {name}{place}.")));
                    }
                    (Err(why), Some(c)) => c.problem = Some(why),
                    (Err(why), None) => this.problem = Some(format!("Not committed: {why}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What they should know before it is in the history of the project, and the icon of each.
    fn commit_doubts(&self, commit: &Commit) -> Vec<(&'static str, String)> {
        let Some(task) = self.world.tasks.get(&commit.task) else {
            return Vec::new();
        };
        let verdict = self.world.verdict(task);
        let mut all = Vec::new();
        match verdict {
            Verdict::Proven => {}
            Verdict::Failed => all.push("A check of this work failed."),
            Verdict::Outdated => all.push("The code changed after it was checked."),
            Verdict::Unproven => all.push("Nothing shows that this work does what it says."),
        }
        let mut all: Vec<_> = (all.into_iter())
            .map(|text| (verdict_name(verdict), text.to_string()))
            .collect();
        if commit.old {
            let text = "The checks changed after you wrote this message.";
            all.push(("outdated", text.to_string()));
        }
        let diff = self.diffs.get(&task.id);
        if let Some([one, more @ ..]) = diff.map(|d| d.rewritten_tests()).as_deref() {
            let also = match more.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            all.push((
                "file",
                format!("It also rewrote a test: {one}{also}. A pass says less until you read it."),
            ));
        }
        all
    }

    pub fn draw_commit(&self, c: &Commit, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let ready = c.ready.as_ref().and_then(|r| r.as_ref().ok());
        let nothing = ready.is_some_and(|r| r.files.is_empty());
        let title = match ready.map(|r| &*r.branch) {
            Some("") | None => "Commit".to_string(),
            Some(branch) => format!("Commit on {branch}"),
        };
        let doubts = self.commit_doubts(c);
        let about = match &c.ready {
            None => "Asking git".to_string(),
            Some(Err(why)) => why.clone(),
            Some(Ok(_)) if nothing => {
                "Nothing to commit: what is here is as in the last commit.".into()
            }
            Some(Ok(_)) => "These files as they are now. The rest of the project stays as it is, \
                            and nothing is pushed."
                .into(),
        };
        let can = ready.is_some() && !nothing;
        let busy = self.committing.contains(&c.task);
        let left = ready.filter(|r| !r.left.is_empty()).map(|r| {
            let few = r
                .left
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let more = match r.left.len().saturating_sub(4) {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            format!(
                "Not in this commit: {few}{more}. Git ignores them here, they are outside this \
                 folder, or Alibi did not keep what changed in them."
            )
        });
        // There from the start, so the keyboard has where to be while git is asked.
        let writes = can || c.ready.is_none();
        let files = ready.map(|r| r.files.clone()).unwrap_or_default();
        let tall = px((files.len() as f32 * 28.).min(190.));
        div()
            // The box hears it by itself, and the files of the list do not.
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let Some(Overlay::Commit(c)) = &this.overlay else {
                    return;
                };
                let writing = c.message.focus_handle(cx).is_focused(window);
                let key = &e.keystroke;
                if key.key == "enter" && key.modifiers.control && !writing {
                    cx.stop_propagation();
                    if std::mem::take(&mut this.let_go) {
                        this.commit(window, cx);
                    }
                }
            }))
            .flex()
            .flex_col()
            .min_h_0()
            .p(px(24.))
            .child(Self::sheet_title(&title))
            .child(div().mt(px(6.)).text_color(p.muted).child(about))
            .children(doubts.into_iter().map(|(name, text)| {
                let color = if name == "failed" { p.bad } else { p.warn };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(10.))
                    .text_color(color)
                    .child(icon(name, 14., color))
                    .child(div().flex_1().min_w_0().child(text))
            }))
            .when(writes, |d| {
                d.child(div().mt(px(14.)).child(Textarea::new(&c.message)))
            })
            .when(can, |d| {
                d.child(
                    // All of them are seen, or it is seen that there are more.
                    div()
                        .mt(px(12.))
                        .flex_shrink_1()
                        .h(tall)
                        .min_h(tall.min(px(62.)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .size_full()
                                .children(files.into_iter().enumerate().map(|(i, file)| {
                                    let on = !c.left_out.contains(&file);
                                    let state = if on { "in the commit" } else { "left out" };
                                    let row = div()
                                        .id(("file", i))
                                        .named(format!("{file}, {state}"), &p)
                                        .role(Role::CheckBox)
                                        .aria_toggled(on.into())
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(10.))
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(p.hover))
                                        .child(match on {
                                            true => icon("proven", 14., p.text),
                                            false => icon("ring", 14., p.muted),
                                        })
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(MONO)
                                                .text_size(px(12.5))
                                                .when(!on, |d| d.text_color(p.muted))
                                                .child(file.clone()),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(Overlay::Commit(c)) = &mut this.overlay
                                                && !c.left_out.remove(&file)
                                            {
                                                c.left_out.insert(file.clone());
                                            }
                                            cx.notify();
                                        }));
                                    in_sight(row)
                                }))
                                .overflow_y_scrollbar(),
                        ),
                )
            })
            .children(left.map(|text| {
                div()
                    .mt(px(10.))
                    .text_size(px(12.5))
                    .text_color(p.muted)
                    .child(text)
            }))
            .children(c.problem.as_ref().map(|why| {
                div()
                    .mt(px(10.))
                    .flex()
                    .flex_col()
                    .max_h(px(150.))
                    .text_color(p.bad)
                    .child(div().flex_none().child(why.clone()))
                    .overflow_y_scrollbar()
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .pt(px(16.))
                    .when(can, |d| {
                        let word = match busy {
                            true => "Committing",
                            false if c.told.is_some() => "Commit anyway",
                            false => "Commit",
                        };
                        d.child(
                            button("commit-now", "commit", word, "Ctrl Enter", true, &p)
                                .when(busy, |b| b.opacity(0.6))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.commit(window, cx)),
                                ),
                        )
                    })
                    .child(
                        button("cancel", "close", "Close", "Esc", false, &p).on_click(
                            cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_message_only_says_what_was_shown() {
        let mut world = World::default();
        let history = alibi_sim::Simulator::new(7).history(30, now());
        history.into_iter().for_each(|c| world.apply(c));
        let of = |title: &str| {
            let task = world.tasks.values().find(|t| t.title == title).unwrap();
            message(&world, task, &[])
        };
        let proven = of("Fix the cart total");
        assert!(
            proven.starts_with(
                "Fix the cart total\n\nChecked:\n- All tests pass (npm test: 42 passed)"
            )
        );
        let failed = of("Reject expired coupons");
        assert!(failed.contains("Not shown to work:\n- FAILED: All tests pass (npm test"));
        let unproven = of("Make search twice as fast");
        assert!(!unproven.contains("Checked:") && unproven.contains("Not shown to work:"));
    }

    #[test]
    fn a_message_kept_for_later_never_says_old_checks() {
        let before = "Fix it\n\nChecked:\n- Tests pass";
        let made = "Fix it\n\nNot shown to work:\n- FAILED: Tests pass";
        let of = |words: &str, made| renewed(words.into(), before, made);
        let own = "Fix the total\n\nBecause of tax.\n\nChecked:\n- Tests pass";
        assert_eq!(of(own, before), (own.into(), false));
        let new = "Fix the total\n\nBecause of tax.\n\nNot shown to work:\n- FAILED: Tests pass";
        assert_eq!(of(own, made), (new.into(), false));
        // What they wrote over is theirs, so they are only told.
        assert_eq!(of("Mine", made), ("Mine".into(), true));
    }
}
