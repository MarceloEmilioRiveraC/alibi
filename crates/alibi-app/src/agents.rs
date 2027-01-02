//! Every agent, whoever launched it, and what the picked one is doing right now.

use alibi_agents::programs;
use alibi_core::*;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, Edge};
use crate::chrome::{NEAR, meter};
use crate::live::Start;
use crate::menu::Of;
use crate::motion::pulse;
use crate::sidebar::{standing_ink, standing_mark};
use crate::strip::*;
use crate::theme::px;
use crate::theme::*;
use crate::tree::Now;
use crate::ui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    NeedsYou,
    Working,
    Local,
    Earlier,
}

impl Filter {
    const ALL: [Filter; 5] = [
        Filter::All,
        Filter::NeedsYou,
        Filter::Working,
        Filter::Local,
        Filter::Earlier,
    ];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::NeedsYou => "Needs you",
            Filter::Working => "Working",
            Filter::Local => "Local models",
            Filter::Earlier => "Earlier",
        }
    }

    fn keeps(self, a: &Agent, standing: Standing) -> bool {
        match self {
            Filter::All | Filter::Earlier => true,
            Filter::NeedsYou => standing.waits(),
            Filter::Working => matches!(a.state, AgentState::Working | AgentState::Starting),
            Filter::Local => a.is_local,
        }
    }
}

/// What to do about it is the user's call, so it says what comes next.
pub const NEARLY_FULL: &str = "Almost full. Soon it sums up what it knows, and may forget details.";
/// Steps shown before the rest is asked for.
const FEW_STEPS: usize = 6;

/// How tall an agent is in the list.
pub const ROW: f32 = 38.;
/// Minutes shown in the small strip of each row.
const RECENT: Millis = 12 * 60_000;

impl Alibi {
    /// Sessions followed by the agents they launched, at any depth.
    pub fn family_order(&self, filter: Filter) -> Vec<(Id, usize)> {
        fn visit(
            (world, now): (&World, &Now),
            open: &dyn Fn(Id) -> bool,
            parent: Option<Id>,
            depth: usize,
            filter: Filter,
            out: &mut Vec<(Id, usize)>,
        ) {
            let mut all: Vec<&Agent> = world.children(parent).collect();
            // Whoever stopped for the user goes first, and with them their session.
            all.sort_by_key(|a| !now.family(a.id).waits());
            for a in all {
                let at = out.len();
                if depth == 0 && !open(a.id) {
                    continue;
                }
                out.push((a.id, depth));
                visit((world, now), open, Some(a.id), depth + 1, filter, out);
                if out.len() == at + 1 && !filter.keeps(a, now.standing(a.id)) {
                    out.pop();
                }
            }
        }
        let mut out = Vec::new();
        let earlier = filter == Filter::Earlier;
        visit(
            (&self.world, &self.now_all),
            &|id| self.is_open(id) != earlier,
            None,
            0,
            filter,
            &mut out,
        );
        out
    }

    pub fn agents_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        if let Some(id) = self.terminal.filter(|id| self.live.contains_key(id)) {
            return self.session_view(id, window, cx).into_any_element();
        }
        if self.world.agents.is_empty() {
            return self.welcome(cx).into_any_element();
        }
        self.rows = self.family_order(self.filter);
        if self.rows.is_empty() && self.filter == Filter::All {
            // Nothing is open, so the sessions of other days are what there is to see.
            self.filter = Filter::Earlier;
            self.rows = self.family_order(self.filter);
        }
        if self
            .agent
            .is_none_or(|id| !self.world.agents.contains_key(&id))
        {
            self.agent = self
                .world
                .needs_you()
                .first()
                .map(|a| a.id)
                .or(self.rows.first().map(|r| r.0));
        }
        if std::mem::take(&mut self.show_agent) {
            let place = |this: &Self| this.rows.iter().position(|(id, _)| Some(*id) == this.agent);
            for filter in [self.filter, Filter::All, Filter::Earlier] {
                if place(self).is_some() {
                    break;
                }
                self.filter = filter;
                self.rows = self.family_order(filter);
            }
            if let Some(at) = place(self) {
                self.agents_scroll
                    .scroll_to_item(at, ScrollStrategy::Center);
            }
        }
        let wide = self.has_room_beside(window);
        div()
            .flex()
            .when(!wide, |d| d.flex_col())
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .flex_none()
                            .gap(px(4.))
                            .px(px(16.))
                            .py(px(12.))
                            .children(Filter::ALL.map(|f| {
                                let on = self.filter == f;
                                let total = self
                                    .family_order(f)
                                    .iter()
                                    .filter(|(id, _)| {
                                        f.keeps(&self.world.agents[id], self.now_all.standing(*id))
                                    })
                                    .count();
                                div()
                                    .id(f.label())
                                    .named(format!("{} {total}", f.label()), &p)
                                    .aria_selected(on)
                                    .flex()
                                    .gap(px(6.))
                                    .px(px(11.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(p.select))
                                    .when(!on, |d| d.text_color(p.muted).hover(|s| s.bg(p.hover)))
                                    .child(f.label())
                                    .child(div().text_color(p.muted).child(total.to_string()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter = f;
                                        // The panel tells about somebody in the list.
                                        let rows = this.family_order(f);
                                        if !rows.iter().any(|(id, _)| Some(*id) == this.agent) {
                                            this.agent = rows.first().map(|(id, _)| *id);
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(if self.rows.is_empty() {
                        div()
                            .px(px(28.))
                            .py(px(20.))
                            .text_color(p.muted)
                            .child("No agent matches this filter.")
                            .into_any_element()
                    } else {
                        let rows = cx.processor(|this, range, _, cx| this.parts.rows(range, cx));
                        uniform_list("agents", self.rows.len(), rows)
                            .flex_1()
                            .track_scroll(&self.agents_scroll)
                            .into_any_element()
                    }),
            )
            .children(self.agent.map(|_| match wide {
                true => self.about_side(cx).into_any_element(),
                false => self.parts.about(None),
            }))
            .into_any_element()
    }

    /// Whether the panel about an agent fits beside the page, which the side bar makes narrower.
    fn has_room_beside(&self, window: &Window) -> bool {
        window.viewport_size().width - px(self.side_width(window)) > px(940.)
    }

    /// What there is to know about the agent that is chosen, or the one whose terminal is open.
    pub fn about_agent(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wide = self.has_room_beside(window);
        let id = self.agent.or(self.terminal);
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(id.map(|id| self.agent_panel(id, wide, cx)))
    }

    /// The terminal of a session, with the agents it launched beside it.
    fn session_view(
        &mut self,
        id: Id,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let terminal = self.live[&id].terminal.clone();
        let agent = self.world.agents.get(&id);
        let ended = self.session_of(id).is_none();
        let workers = self.world.children(Some(id)).count();
        let side = self.has_room_beside(window);
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.))
                            .h(px(48.))
                            .px(px(12.))
                            .border_b_1()
                            .border_color(p.line)
                            .children(agent.map(|a| state_mark(a.state, &p)))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(agent.map(|a| a.name.clone()).unwrap_or_default()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(p.muted)
                                    .child(agent.map(|a| a.cwd.clone()).unwrap_or_default()),
                            )
                            .when(workers > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(p.muted)
                                        .child(count(workers, "worker", "workers")),
                                )
                            })
                            .when(ended, |d| {
                                d.child(
                                    button("resume", "again", "Continue", "", true, &p)
                                        .h(px(30.))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.resume(id, None, window, cx)
                                        })),
                                )
                            }),
                    )
                    .child(div().flex_1().min_h_0().child(terminal)),
            )
            .when(side, |d| d.child(self.about_side(cx)))
    }

    /// The panel about an agent, with the strip that folds it.
    fn about_side(&self, cx: &mut Context<Self>) -> Div {
        let shown = self.settings.about_shown;
        let rail = fold_rail("fold-about", "the details", shown, false, &palette(cx))
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.about_shown ^= true, cx)));
        div()
            .flex()
            .flex_none()
            .h_full()
            .when(shown, |d| d.child(self.edge(Edge::About, cx)))
            .child(rail)
            .when(shown, |d| {
                d.child(self.parts.about(Some(self.settings.about - RAIL)))
            })
    }

    /// Opens a closed session again, with everything it remembers.
    /// Opens a closed session where it ended, with something to tell it or not.
    pub fn resume(
        &mut self,
        id: Id,
        prompt: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self.world.agents.get(&id).cloned() else {
            return;
        };
        let start = Start {
            folder: a.cwd.into(),
            program: programs::of(&a.kind).unwrap_or(programs::first()),
            name: a.name,
            // The same one it had, not whatever is the default today.
            model: Some(a.model).filter(|m| !m.is_empty()),
            prompt,
            phone: self.settings.phone,
            chrome: false,
            effort: String::new(),
            again: Some(id),
        };
        self.start_session(start, window, cx);
    }

    /// Talking to a worker directly. Whoever started it hears about it when it asks.
    fn worker_controls(&self, id: Id, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let live = self
            .world
            .agents
            .get(&id)
            .is_some_and(|a| a.state.is_live());
        let busy = self.crew.is_busy(id) || (self.is_demo() && live);
        let can_stop = self.crew.can_stop(id) || (self.is_demo() && live);
        if let Some((_, letter)) = self.letter.as_ref().filter(|(to, _)| *to == id) {
            return div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .mt(px(16.))
                .child(Textarea::new(letter))
                .when(busy, |d| {
                    d.child(
                        div()
                            .text_color(p.muted)
                            .child("It reads this when its current turn ends."),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            button("letter", "back", "Send", "Ctrl Enter", true, &p).on_click(
                                cx.listener(|this, _, window, cx| this.send_letter(window, cx)),
                            ),
                        )
                        .child(
                            button("no-letter", "close", "Cancel", "Esc", false, &p).on_click(
                                cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                            ),
                        ),
                );
        }
        div()
            .flex()
            .gap(px(8.))
            .mt(px(16.))
            .child(
                button("write", "back", "Write to it", "", false, &p).on_click(
                    cx.listener(move |this, _, window, cx| this.write_to(id, window, cx)),
                ),
            )
            .when(can_stop, |d| {
                d.child(
                    button("stop", "close", "Stop it", "", false, &p)
                        .on_click(cx.listener(move |this, _, _, cx| this.stop_worker(id, cx))),
                )
            })
    }

    pub fn agent_row(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let now = self.now;
        // What it does says more than the small strip, so the strip goes first.
        let wide = window.viewport_size().width > px(1500.);
        let narrow = window.viewport_size().width - px(self.side_width(window)) < px(520.);
        let row = || {
            let (id, depth) = *self.rows.get(i)?;
            let a = self.world.agents.get(&id)?;
            let events = self.world.events(id);
            let on = self.agent == Some(id);
            let doing = self.doing_now(a);
            let standing = self.now_all.standing(id);
            let lead = depth == 0;
            let speaks = lead.then(|| self.now_all.speaks(id));
            // Since when it waits, was last seen doing something, or is over.
            let since = match a.ended_at.filter(|_| !a.state.is_live()) {
                Some(at) => at,
                None => events.last().map_or(a.started_at, |e| e.at),
            };
            Some(
                div()
                    .w_full()
                    .px(px(8.))
                    .child(
                        div()
                            .id(("agent", id as u64))
                            .named(format!("{}, {}", a.name, state_word(a.state)), &p)
                            .aria_selected(on)
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .h(px(ROW))
                            .pl(px(10. + 18. * depth as f32))
                            .pr(px(10.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .when(on, |d| d.bg(p.select))
                            .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                            .child(match speaks {
                                // A session speaks for everyone under it, as in the sidebar.
                                Some(s) if s <= Standing::Failed => standing_mark(s, &p),
                                _ if a.state == AgentState::Working => {
                                    pulse(self.is_fresh(id), p.info, p.info).into_any_element()
                                }
                                _ => self.mark_of(a, &p),
                            })
                            .child(
                                div()
                                    .w(px(200. - 18. * depth as f32))
                                    .map(|d| match narrow {
                                        true => d.flex_1().min_w_0(),
                                        false => d.flex_none(),
                                    })
                                    .truncate()
                                    .font_weight(if lead {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child(a.name.clone()),
                            )
                            .when(!narrow, |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(standing_ink(standing, &p))
                                        .child(doing),
                                )
                            })
                            // Who asks something gets the room to say it.
                            .when(wide && !standing.waits(), |d| {
                                d.child(
                                    strip(
                                        bars(events, now - RECENT, now, now),
                                        now - RECENT,
                                        now,
                                        p,
                                    )
                                    .w(px(76.))
                                    .flex_none()
                                    .h(px(16.)),
                                )
                            })
                            .when(lead, |d| d.children(self.context_ring(id, false, &p)))
                            .child(
                                div()
                                    .w(px(74.))
                                    .flex_none()
                                    .text_right()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(ago(since, now)),
                            )
                            .when(!narrow, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(6.))
                                        .w(px(92.))
                                        .flex_none()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .when(a.is_local, |d| d.child(icon("chip", 13., p.muted)))
                                        .child(div().truncate().child(model_name(&a.model))),
                                )
                            })
                            .when(lead, |d| {
                                d.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                        this.open_menu(Of::Session(id), e.position, window, cx)
                                    }),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.agent = Some(id);
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            )
        };
        row().unwrap_or_else(|| Empty.into_any_element())
    }

    /// One agent seen directly, without asking the one that launched it.
    fn agent_panel(&self, id: Id, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let Some(a) = self.world.agents.get(&id) else {
            return div().into_any_element();
        };
        let events = self.world.events(id);
        let resumable = !self.is_demo()
            && a.parent_id.is_none()
            && a.external_id.is_some()
            && self.session_of(id).is_none()
            && self.terminal.is_none();
        let boss = a
            .parent_id
            .and_then(|b| self.world.agents.get(&b))
            .map(|b| format!("Launched by {}", b.name));
        let task = self
            .world
            .tasks
            .values()
            .rfind(|t| t.agent_id == id && t.finished_at.is_some())
            .map(|t| t.id);
        let accepted =
            task.filter(|t| (self.world.tasks.get(t)).is_some_and(|t| t.accepted_at().is_some()));
        // It has no line of its own to write in.
        let inside = (!self.is_worker(id) && a.parent_id.is_some() && a.state.is_live())
            .then_some("It works inside the session that launched it, so that is the one to write to or to stop.");
        let mut files: Vec<(&str, usize)> = Vec::new();
        for path in events
            .iter()
            .filter(|e| e.kind == EventKind::Edit)
            .filter_map(|e| e.path.as_deref())
        {
            match files.iter_mut().find(|(f, _)| *f == path) {
                Some((_, n)) => *n += 1,
                None => files.push((path, 1)),
            }
        }
        files.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let last = events.last().map(|e| e.id);
        let all_steps = self.is_unfolded("steps", false);
        let steps = if all_steps { 40 } else { FEW_STEPS };
        let head = |text: &str| {
            div()
                .mt(px(20.))
                .mb(px(6.))
                .text_size(px(12.))
                .text_color(p.muted)
                .child(text.to_string())
        };

        div()
            .flex()
            .flex_col()
            .flex_none()
            .size_full()
            .when(wide, |d| d.border_l_1())
            .when(!wide, |d| d.border_t_1())
            .bg(p.sheet)
            .border_color(p.line)
            .child(
                div()
                    .id("about")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .px(px(20.))
                            .py(px(18.))
                            .child(
                                div()
                                    .font_family(DISPLAY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(20.))
                                    .line_height(relative(1.25))
                                    .child(a.name.clone()),
                            )
                            .child(div().mt(px(4.)).text_color(p.muted).child(who(a)))
                            .children(boss.map(|b| div().text_color(p.muted).child(b)))
                            .when_some(self.world.decision(id), |d, choice| {
                                d.child(
                                    div()
                                        .mt(px(16.))
                                        .p(px(14.))
                                        .rounded(px(8.))
                                        .bg(p.hover)
                                        .child(
                                            waiting_title(&p),
                                        )
                                        .child(
                                            div()
                                                .mt(px(4.))
                                                .text_size(px(14.))
                                                .child(choice.text.clone()),
                                        )
                                        .child(
                                            div().flex().mt(px(12.)).child(
                                                button("decide", "back", "Decide", "", true, &p)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.answer(id, window, cx)
                                                        },
                                                    )),
                                            ),
                                        ),
                                )
                            })
                            .when_some(self.ask_of(id), |d, ask| d.child(self.ask_box(&ask, cx)))
                            .when_some(self.world.question(id).filter(|_| self.ask_of(id).is_none()), |d, q| {
                                d.child(
                                    div()
                                        .mt(px(16.))
                                        .p(px(14.))
                                        .rounded(px(8.))
                                        .bg(p.hover)
                                        .child(
                                            waiting_title(&p),
                                        )
                                        .child(
                                            div()
                                                .mt(px(4.))
                                                .text_size(px(14.))
                                                .child(q.to_string()),
                                        )
                                        .when(self.terminal.is_none(), |d| {
                                            d.child(
                                                div().flex().mt(px(12.)).child(
                                                    button(
                                                        "answer",
                                                        "terminal",
                                                        "Answer in the terminal",
                                                        "",
                                                        true,
                                                        &p,
                                                    )
                                                    .track_focus(&self.to_answer)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if this.is_demo() {
                                                                this.problem = Some("This is the demo: there is no terminal behind this question.".into());
                                                                return cx.notify();
                                                            }
                                                            this.answer(id, window, cx)
                                                        },
                                                    )),
                                                ),
                                            )
                                        }),
                                )
                            })
                            .children(inside.map(|t| div().mt(px(12.)).text_color(p.muted).child(t)))
                            .children(self.spent(id, &p))
                            .children(self.pull_chip(id, "pull-about", cx).map(|c| div().flex().ml(px(-7.)).mt(px(8.)).child(c)))
                            .when_some(
                                task.filter(|t| {
                                    self.world.review_queue().iter().any(|(q, _)| q.id == *t)
                                }),
                                |d, t| {
                                    d.child(
                                        div().flex().mt(px(16.)).child(
                                            button("see", "seal", "Review its work", "", self.world.decision(id).is_none(), &p)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_task(t, cx)
                                                })),
                                        ),
                                    )
                                },
                            )
                            .when_some(accepted, |d, t| {
                                d.child(
                                    div().flex().mt(px(16.)).child(
                                        button("see", "seal", "What you accepted", "", false, &p)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_task(t, cx)
                                            })),
                                    ),
                                )
                            })
                            .when(self.settings.arranged.archived.contains(&id), |d| {
                                d.child(
                                    div().flex().mt(px(16.)).child(
                                        button(
                                            "unarchive",
                                            "back",
                                            "Take out of the archive",
                                            "",
                                            false,
                                            &p,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.change(
                                                    |s| _ = s.arranged.archived.remove(&id),
                                                    cx,
                                                )
                                            }),
                                        ),
                                    ),
                                )
                            })
                            .when(resumable, |d| {
                                d.child(
                                    div().flex().mt(px(16.)).child(
                                        button(
                                            "continue",
                                            "again",
                                            "Continue this session",
                                            "",
                                            false,
                                            &p,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.resume(id, None, window, cx)
                                            }),
                                        ),
                                    ),
                                )
                            })
                            .when(
                                self.terminal.is_none()
                                    && !self.is_worker(id)
                                    && self.session_of(id).is_some()
                                    && self.world.question(id).is_none(),
                                |d| {
                                    d.child(
                                        div().flex().mt(px(16.)).child(
                                            button(
                                                "terminal-of",
                                                "terminal",
                                                "Open its terminal",
                                                "",
                                                false,
                                                &p,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    this.open_session_of(id, window, cx)
                                                }),
                                            ),
                                        ),
                                    )
                                },
                            )
                            .children(self.is_worker(id).then(|| self.worker_controls(id, cx)))
                            .when_some(self.own_branch(a), |d, branch| {
                                d.child(head("Its own branch")).child(
                                    div()
                                        .truncate()
                                        .font_family(MONO)
                                        .text_size(px(12.5))
                                        .child(branch),
                                )
                            })
                            .when_some(self.crew.said(id), |d, said| {
                                d.child(head("What it says")).child(said.to_string())
                            })
                            .when(!events.is_empty(), |d| {
                                d.child(head(&tally(events))).child(
                                    strip(
                                        bars(
                                            events,
                                            a.started_at,
                                            a.ended_at.unwrap_or(self.now),
                                            self.now,
                                        ),
                                        a.started_at,
                                        a.ended_at.unwrap_or(self.now),
                                        p,
                                    )
                                    .w_full()
                                    .h(px(26.)),
                                )
                            })
                            .when(!files.is_empty(), |d| {
                                d.child(head("Files it changed")).children(
                                    files.iter().take(6).enumerate().map(|(i, (f, n))| {
                                        let file = f.to_string();
                                        div()
                                            .id(("changed", i))
                                            .named(format!("Open {}", self.short_path(f)), &p)
                                            .cursor_pointer()
                                            .hover(|s| s.underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_in_editor(id, Some((&file, None)), cx)
                                            }))
                                            .flex()
                                            .justify_between()
                                            .gap(px(10.))
                                            .py(px(2.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(MONO)
                                                    .text_size(px(12.5))
                                                    .child(self.short_path(f)),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_color(p.muted)
                                                    .child(count(*n, "edit", "edits")),
                                            )
                                    }),
                                )
                            })
                            .when(!events.is_empty(), |d| d.child(head("Latest steps")))
                            .children(events.iter().rev().take(steps).map(|e| {
                                let time = match e.duration_ms {
                                    0 if Some(e.id) == last && a.state.is_live() => "now".into(),
                                    0..10_000 => ago(e.at, self.now),
                                    ms => format!("took {}, {}", lasted(ms), ago(e.at, self.now)),
                                };
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .py(px(3.))
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .flex_none()
                                            .rounded(px(2.))
                                            .bg(p.event(e.kind)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(self.short_path(&e.summary)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(p.muted)
                                            .child(time),
                                    )
                            }))
                            .when(events.len() > FEW_STEPS, |d| {
                                let text = match all_steps {
                                    true => "Show fewer steps",
                                    false => "Show more steps",
                                };
                                d.child(div().flex().mt(px(6.)).ml(px(-7.)).child(
                                    quiet_button(
                                        "steps",
                                        if all_steps { "down" } else { "right" },
                                        text,
                                        &p,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.fold("steps".into(), !all_steps, cx)
                                        },
                                    )),
                                ))
                            })
                            .overflow_y_scrollbar(),
                    ),
            )
            .into_any_element()
    }
}

impl Alibi {
    /// How full its memory is and what it cost, as far as its program says.
    pub fn spent(&self, id: Id, p: &Palette) -> Option<Div> {
        let context = self.context(id);
        let cost = self.world.usage(id).cost_usd.filter(|cost| *cost > 0.);
        let near = context.is_some_and(|used| used >= NEAR);
        (context.is_some() || cost.is_some()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .mt(px(10.))
                .text_size(px(12.))
                .text_color(p.muted)
                .when_some(context, |d, used| {
                    d.child("Context")
                        .child(meter(used, 70., if near { p.warn } else { p.muted }, p))
                        .child(format!("{used:.0} % used"))
                })
                // What the program counts, at list prices. With a plan nothing of it is charged.
                .when_some(cost, |d, cost| {
                    d.child(div().ml(px(8.)).child(format!("about ${cost:.2}")))
                })
                .when(near, |d| {
                    d.child(div().w_full().text_color(p.text).child(NEARLY_FULL))
                })
        })
    }

    /// The result of whoever finished, or else how it is.
    pub fn mark_of(&self, a: &Agent, p: &Palette) -> AnyElement {
        match self.now_all.standing(a.id) {
            Standing::Working | Standing::Quiet => state_mark(a.state, p),
            s => standing_mark(s, p),
        }
    }
}

pub fn state_mark(s: AgentState, p: &Palette) -> AnyElement {
    match s {
        AgentState::NeedsYou => icon("question", 14., p.warn).into_any_element(),
        AgentState::Failed => icon("failed", 14., p.bad).into_any_element(),
        AgentState::Done => icon("seal", 14., p.muted).into_any_element(),
        AgentState::Closed => icon("ring", 14., p.muted.opacity(0.5)).into_any_element(),
        AgentState::Working | AgentState::Starting => div()
            .size(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(7.)).rounded_full().bg(p.info))
            .into_any_element(),
    }
}
