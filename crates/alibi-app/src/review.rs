//! The answer to "is this done?": a sentence, then each claim beside its proof.

use alibi_core::{Task, *};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, Edge};
use crate::keys::hint;
use crate::menu::Undo;
use crate::motion::*;
use crate::strip::*;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// The verdict in one sentence, always saying what was checked and never that it is "correct".
pub fn sentence(world: &World, task: &Task) -> String {
    let claims = world.claims(task.id).iter();
    let claims: Vec<_> = claims.filter(|c| !world.is_look(c.id)).collect();
    let total = claims.len();
    let with = |v: Verdict| {
        claims
            .iter()
            .filter(|c| world.claim_verdict(task, c.id) == v)
            .count()
    };
    match world.verdict(task) {
        Verdict::Proven if total == 1 => {
            "The only claim has evidence, and the code has not changed since.".into()
        }
        Verdict::Proven if total == 2 => {
            "Both claims have evidence, and the code has not changed since.".into()
        }
        Verdict::Proven => {
            format!("All {total} claims have evidence, and the code has not changed since.")
        }
        Verdict::Outdated if total == 1 => "The code changed after this was checked.".into(),
        Verdict::Failed if total == 1 => "The check failed.".into(),
        Verdict::Outdated => format!(
            "The code changed after {} of {total} claims was checked.",
            with(Verdict::Outdated)
        ),
        Verdict::Failed => format!(
            "A check failed for {} of {total} claims.",
            with(Verdict::Failed)
        ),
        Verdict::Unproven if total == 0 => {
            "The agent changed files, but nothing was run to check them.".into()
        }
        Verdict::Unproven if hidden(world, task) => {
            "A check ran, but it does not count as proof. Run it again to know.".into()
        }
        Verdict::Unproven if total == 1 => "There is only the agent's word for it.".into(),
        Verdict::Unproven => format!(
            "{} of {total} claims rest only on the agent's word.",
            with(Verdict::Unproven)
        ),
    }
}

/// Whether a check ran in a way that proves nothing, and running it again would settle it.
fn hidden(world: &World, task: &Task) -> bool {
    world.claims(task.id).iter().any(|c| {
        let newest = world
            .evidence(c.id)
            .iter()
            .max_by_key(|e| (e.created_at, e.id));
        newest.is_some_and(|e| {
            e.kind == EvidenceKind::Note
                && e.level == Level::Observed
                && alibi_recorder::can_rerun(&e.subject)
        })
    })
}

impl Alibi {
    pub fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        if self.task.is_none() {
            self.task = self.world.review_queue().first().map(|(t, _)| t.id);
        }
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)).cloned() else {
            return self.nothing_to_review(cx).into_any_element();
        };
        let (id, by) = (task.id, task.agent_id);
        let said = self.remarks.get(&id).map_or(0, Vec::len) + self.half_said(id);
        let narrow = window.viewport_size().width < px(1120.);
        // In a tight page the buttons drop their keys, so that they stay in one row.
        let side = self.side_width(window);
        let page = window.viewport_size().width - px(side);
        let tight = page * if narrow { 1. } else { 1. - self.proof_part() } < px(500.);
        let thin = page < px(480.);
        let hint = |name| match tight {
            true => String::new(),
            false => hint(name),
        };
        // Then the verdict and why are one line, so that a warning under them fits.
        let short = narrow && window.viewport_size().height < px(700.);
        let verdict = self.world.verdict(&task);
        let agent = self.world.agents.get(&task.agent_id);
        let boss = agent
            .and_then(|a| self.world.agents.get(&a.parent_id?))
            .map(|b| format!(", for {}", b.name))
            .unwrap_or_default();
        let about = agent.map(|a| format!("{}{boss}", who(a)));
        let claims = self.world.claims(task.id).to_vec();
        let edited = self.world.edited(&task);
        let rows = claims.len() + usize::from(edited);
        self.claim = self.claim.min(rows.saturating_sub(1));
        let picked = claims.get(self.claim).cloned();
        // The one thing worth doing next gets the bright button.
        let recheck = verdict == Verdict::Outdated
            || (verdict == Verdict::Unproven && hidden(&self.world, &task));
        let busy = self.rerunning.contains(&task.id);
        let rewritten = self
            .diffs
            .get(&task.id)
            .and_then(|d| match &d.rewritten_tests()[..] {
                [] => None,
                [one] => Some(format!(
                    "It also rewrote a test: {one}. Read that change first."
                )),
                [one, more @ ..] => Some(format!(
                    "It also rewrote {} tests, like {one}. Read those changes first.",
                    more.len() + 1
                )),
            });
        // Said here because the list of them can be under the end of the page.
        let missing = self.world.report(id).map_or(0, |r| r.missing.len());
        let left = (missing > 0).then(|| {
            let things = count(missing, "thing", "things");
            format!("The agent says it left {things} missing or not checked.")
        });
        let took = task.accepted_at().is_some();
        let accepted = task.reviewed_at.map(|at| {
            let when = ago(at, self.now);
            match task.accepted_as().filter(|v| *v != verdict) {
                _ if !took => format!("You sent this back {when}."),
                Some(then) => {
                    let then = verdict_word(then).to_lowercase();
                    format!("You accepted this {when}. Then it was: {then}.")
                }
                None => format!("You accepted this {when}."),
            }
        });
        // While writing in a short window, there is only room for what is written.
        let room = !(narrow && self.is_writing() && window.viewport_size().height < px(700.));
        let asks = self.world.decision(by).is_some();
        // Until the user is on that change, accepting is not what comes next.
        let read_first = rewritten.is_some() && self.claim + 1 != rows;
        if edited && self.claim + 1 == rows && self.diffs.contains_key(&id) {
            self.seen.insert(id);
        }
        let answerable = self.is_demo()
            || self.is_worker(task.agent_id)
            || self.session_of(task.agent_id).is_some();
        let last_word = match verdict {
            Verdict::Proven => "Accept",
            _ => "Accept anyway",
        };

        // The end of the page fades, so that what goes on under the buttons is seen to go on.
        let fade = (self.veils(&p).1 >= 1.).then(|| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(26.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(p.ground.opacity(0.), 0.),
                    linear_color_stop(p.ground, 1.),
                ))
        });

        let mut lines: Vec<AnyElement> = Vec::new();
        for (i, claim) in claims.iter().enumerate() {
            lines.push(self.claim_row(&task, claim, i, cx).into_any_element());
        }
        if edited {
            lines.push(self.changes_row(&task, claims.len(), cx).into_any_element());
        }

        div()
            .flex()
            .size_full()
            .when(narrow, |d| d.flex_col())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div().relative().flex_1().min_h_0().children(fade).child(
                            div()
                                .flex()
                                .flex_col()
                                .size_full()
                                .px(px(if thin { 16. } else { 28. }))
                                .pt(px(if narrow { 12. } else { 26. }))
                                .pb(px(20.))
                                .child(
                                    div()
                                        .font_family(DISPLAY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(if narrow { 21. } else { 27. }))
                                        .line_height(relative(1.2))
                                        .child(task.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        // Under it when they do not fit beside it.
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .mt(px(6.))
                                        .text_color(p.muted)
                                        .child(
                                            div().flex_auto().min_w_0().truncate().children(about),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .ml(px(-7.))
                                                .gap(px(if thin { 0. } else { 6. }))
                                                .child(
                                                    quiet_button(
                                                        "copy-proof",
                                                        "copy",
                                                        "Copy proof",
                                                        &p,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.copy_proof(id, cx)
                                                    })),
                                                )
                                                .when(edited, |d| {
                                                    d.child(
                                                        quiet_button(
                                                            "commit", "commit", "Commit", &p,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_commit(id, window, cx)
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        quiet_button(
                                                            "go-back", "back", "Go back", &p,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.open_back(id, cx)
                                                            },
                                                        )),
                                                    )
                                                })
                                                .child(
                                                    quiet_button(
                                                        "open-code",
                                                        "folder",
                                                        "Open code",
                                                        &p,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_in_editor(by, None, cx)
                                                    })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(10.))
                                        .mt(px(if narrow { 10. } else { 20. }))
                                        .mb(px(if narrow { 10. } else { 18. }))
                                        .child(div().pt(px(3.)).child(land(
                                            verdict_icon(verdict, 18., &p),
                                            SharedString::from(format!(
                                                "whole {} {}",
                                                task.id,
                                                verdict_name(verdict)
                                            )),
                                            0,
                                        )))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(if short { 14. } else { 16. }))
                                                .when(!short, |d| {
                                                    d.child(
                                                        div()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(verdict_word(verdict)),
                                                    )
                                                })
                                                .child({
                                                    let text = sentence(&self.world, &task);
                                                    let all = format!(
                                                        "{}. {text}",
                                                        verdict_word(verdict)
                                                    );
                                                    let seen =
                                                        if short { all.clone() } else { text };
                                                    spoken("verdict", all).child(seen)
                                                })
                                                .children(accepted.into_iter().chain(left).map(
                                                    |text| {
                                                        div()
                                                            .mt(px(2.))
                                                            .text_color(p.muted)
                                                            .child(text)
                                                    },
                                                ))
                                                .children(rewritten.map(|text| {
                                                    div()
                                                        .id("rewritten")
                                                        .named(text.clone(), &p)
                                                        .mt(px(4.))
                                                        .cursor_pointer()
                                                        .text_color(p.text)
                                                        .hover(|s| s.underline())
                                                        .child(text)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.pick_claim(rows - 1, cx)
                                                            },
                                                        ))
                                                })),
                                        ),
                                )
                                .children(self.asks_card(&task, cx).map(|card| card.mb(px(14.))))
                                .child(self.places.glide(
                                    "claims",
                                    div().flex().flex_col(),
                                    Some(self.claim),
                                    |slab, at| {
                                        slab.w(at.size.width)
                                            .h(at.size.height)
                                            .rounded(px(8.))
                                            .bg(p.hover)
                                    },
                                    lines,
                                ))
                                .children(self.report_card(&task, cx).map(|card| card.mt(px(18.))))
                                .child(self.how_it_went(&task, cx))
                                .overflow_y_scrollbar(),
                        ),
                    )
                    .when(self.is_writing(), |d| {
                        d.child(self.composer(answerable, cx))
                    })
                    .when(!self.is_writing(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .flex_wrap()
                                .gap(px(8.))
                                .px(px(if tight { 18. } else { 28. }))
                                .py(px(if narrow { 9. } else { 14. }))
                                .border_t_1()
                                .border_color(p.line)
                                .when(took, |d| {
                                    d.child(
                                        button("unaccept", "back", "Take it back", "", false, &p)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(what) = this.unaccept(id, cx) {
                                                    this.did(Undo::Said(what));
                                                }
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when(!took, |d| {
                                    d.child(
                                        button(
                                            "accept",
                                            "seal",
                                            last_word,
                                            &hint("accept"),
                                            verdict == Verdict::Proven
                                                && !read_first
                                                && said == 0
                                                && !asks,
                                            &p,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| this.stamp(cx))),
                                    )
                                })
                                .child(
                                    button(
                                        "again",
                                        "again",
                                        if busy { "Checking" } else { "Check again" },
                                        &if busy {
                                            String::new()
                                        } else {
                                            hint("check_again")
                                        },
                                        recheck,
                                        &p,
                                    )
                                    .when(busy, |b| b.opacity(0.6))
                                    .when(!busy, |b| {
                                        b.on_click(
                                            cx.listener(|this, _, _, cx| this.check_again(cx)),
                                        )
                                    }),
                                )
                                .child(
                                    button(
                                        "back",
                                        "back",
                                        &match said {
                                            0 => "Send back".to_string(),
                                            n => format!("Send back ({n})"),
                                        },
                                        &hint("send_back"),
                                        said > 0 || !recheck && verdict != Verdict::Proven,
                                        &p,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| this.write_back(window, cx),
                                    )),
                                ),
                        )
                    }),
            )
            .children(room.then(|| self.proof_side(&task, picked.as_ref(), narrow, window, cx)))
            .into_any_element()
    }

    fn claim_row(
        &self,
        task: &Task,
        c: &Claim,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let v = self.world.claim_verdict(task, c.id);
        let on = self.claim == index;
        let newest = self
            .world
            .evidence(c.id)
            .iter()
            .max_by_key(|e| (e.created_at, e.id));
        let (who, detail) = match newest {
            Some(e) => (checked_by(e), e.summary.clone()),
            None => (
                "Only the agent says so",
                "Nothing was run or shown".to_string(),
            ),
        };
        let row = div()
            .id(("claim", index))
            .named(format!("{}, {}", c.text, verdict_word(v)), &p)
            .aria_selected(on)
            .flex()
            .gap(px(12.))
            .mx(px(-12.))
            .px(px(12.))
            .py(px(12.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(!on, |d| d.hover(|s| s.bg(p.hover.opacity(0.5))))
            .child(div().pt(px(3.)).child(land(
                match self.world.is_look(c.id) {
                    true => icon("play", 16., p.muted),
                    false => verdict_icon(v, 16., &p),
                },
                SharedString::from(format!("{} {}", c.id, verdict_name(v))),
                index + 1,
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(c.text.clone()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .truncate()
                            .text_color(p.muted)
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .pt(px(2.))
                    .text_size(px(12.))
                    .text_color(match self.world.is_look(c.id) {
                        true => p.muted,
                        false => p.words(v),
                    })
                    .child(match v {
                        Verdict::Outdated => "Checked before the last change",
                        Verdict::Failed => "Failed",
                        _ => who,
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick_claim(index, cx)));
        in_sight(row)
    }

    /// What the agent changed: always there to read, never counted as proof.
    /// How much of the page the proof takes, beside the work.
    pub fn proof_part(&self) -> f32 {
        match self.settings.proof_shown {
            true => self.settings.proof.clamp(0.25, 0.7),
            false => 0.,
        }
    }

    /// The proof with the strip that folds it. Folded, only the strip stays.
    fn proof_side(
        &mut self,
        task: &Task,
        claim: Option<&Claim>,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let shown = self.settings.proof_shown;
        let rail = fold_rail("fold-proof", "the proof", shown, narrow, &p)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.proof_shown ^= true, cx)));
        let part = self.proof_part();
        let proof = shown.then(|| self.proof(task, claim, narrow, window, cx));
        let side = div().flex().flex_none();
        if narrow {
            // Under the claims, reading a change needs the room more than they do.
            let tall = if claim.is_none() { 0.58 } else { 0.4 };
            return side
                .flex_col()
                .w_full()
                .when(shown, |d| d.h(relative(tall)))
                .child(rail)
                .children(proof);
        }
        side.h_full()
            .when(shown, |d| {
                d.w(relative(part)).child(self.edge(Edge::Proof, cx))
            })
            .child(rail)
            .children(proof)
    }

    fn changes_row(
        &self,
        task: &Task,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let on = self.claim == index;
        let mut files: Vec<&str> = self
            .world
            .task_events(task)
            .iter()
            .filter(|e| e.kind == EventKind::Edit)
            .filter_map(|e| e.path.as_deref())
            .collect();
        files.sort_unstable();
        files.dedup();
        let size = self
            .diffs
            .get(&task.id)
            .map(|d| format!("{} added, {} removed", d.added, d.removed));
        let row = div()
            .id("changes")
            .named("What it changed", &p)
            .aria_selected(on)
            .flex()
            .items_center()
            .gap(px(12.))
            .mx(px(-12.))
            .mt(px(6.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(!on, |d| d.hover(|s| s.bg(p.hover.opacity(0.5))))
            .child(icon("file", 16., p.muted))
            .child(
                div()
                    .flex_1()
                    .child(format!("Changed {}", count(files.len(), "file", "files"))),
            )
            .children(size.map(|s| div().text_size(px(12.)).text_color(p.muted).child(s)))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_claim(index, cx)));
        in_sight(row)
    }

    fn how_it_went(&self, task: &Task, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let (from, to) = (task.created_at, task.finished_at.unwrap_or(self.now));
        let events = self.world.task_events(task);
        let agent = task.agent_id;
        let row = div()
            .id("work")
            .named("How it went", &p)
            .mt(px(26.))
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .mb(px(8.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(tally(events))
                    .child(format!("{} of work", lasted(to - from))),
            )
            .child(div().w_full().h(px(30.)).with_animation(
                ("strip", task.id as u64),
                draw_strip(),
                {
                    let bars = bars(events, from, to, self.now);
                    move |d, t| d.child(rising_strip(bars.clone(), from, to, p, t).size_full())
                },
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.agent = Some(agent);
                this.show(crate::app::View::Agents, cx);
            }));
        in_sight(row)
    }

    fn nothing_to_review(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        if self.world.agents.is_empty() {
            return self.welcome(cx).into_any_element();
        }
        let counts = self.world.counts();
        div()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(icon("proven", 30., p.good))
            .child(
                div()
                    .mt(px(8.))
                    .font_family(DISPLAY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(22.))
                    .child("Nothing to review"),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .child(match (counts.needs_you, counts.working) {
                        (n, _) if n > 0 => format!(
                            "{} waiting for your answer, on the left.",
                            count(n, "agent is", "agents are")
                        ),
                        (_, 0) => "No agent is working. Open a session to start.".to_string(),
                        (_, n) => format!(
                            "{} still working. Finished work will show up here.",
                            count(n, "agent is", "agents are")
                        ),
                    }),
            )
            .into_any_element()
    }
}
