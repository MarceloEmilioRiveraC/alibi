//! Every project, its sessions and who works for each one. What waits for you comes first.

use alibi_core::{Task, *};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::keys::hint;
use crate::menu::Of;
use crate::motion::*;
use crate::theme::px;
use crate::theme::*;
use crate::tree::{Group, Sorting};
use crate::ui::*;

pub const WIDTH: f32 = 292.;
/// The narrowest and the widest the user can make it.
pub const WIDTHS: (f32, f32) = (220., 480.);

/// The few letters that say how something stands, at the end of its row.
pub fn standing_word(s: Standing) -> &'static str {
    match s {
        Standing::Asks => "asks you",
        Standing::Decides => "decide",
        Standing::Failed => "failed",
        Standing::Unproven => "no evidence",
        Standing::Outdated => "out of date",
        Standing::Proven => "proven",
        Standing::Working => "working",
        Standing::Quiet => "quiet",
    }
}

pub fn standing_mark(s: Standing, p: &Palette) -> AnyElement {
    let (name, color) = match s {
        Standing::Asks | Standing::Decides => ("question", p.warn),
        Standing::Failed => ("failed", p.bad),
        Standing::Unproven => ("unproven", p.doubt()),
        Standing::Outdated => ("outdated", p.doubt()),
        Standing::Proven => ("proven", p.good),
        Standing::Working => return crate::agents::state_mark(AgentState::Working, p),
        Standing::Quiet => ("ring", p.muted.opacity(0.5)),
    };
    icon(name, 14., color).into_any_element()
}

/// The mark beside them has the colour. The words that matter are only brighter.
pub fn standing_ink(s: Standing, p: &Palette) -> Hsla {
    match s {
        Standing::Asks | Standing::Decides | Standing::Failed => p.text,
        Standing::Unproven | Standing::Outdated => p.doubt(),
        _ => p.muted,
    }
}

/// "2 need you, 1 failed, 16 working"
pub fn tally_words(tally: &[(Standing, usize)]) -> String {
    let words = tally.iter().map(|(s, n)| match (s, n) {
        (Standing::Asks, 1) => "1 needs you".to_string(),
        (Standing::Asks, n) => format!("{n} need you"),
        (s, n) => format!("{n} {}", standing_word(*s)),
    });
    words.collect::<Vec<_>>().join(", ")
}

/// The same with the mark and the colour of each, for a glance.
pub fn tally_marks(tally: &[(Standing, usize)], p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.))
        .text_size(px(12.))
        .text_color(p.muted)
        .children(tally.iter().map(|(s, n)| {
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(standing_mark(*s, p))
                .child(n.to_string())
        }))
}

/// The initial of a project on its colour.
pub fn project_badge(name: &str, colour: usize, size: f32) -> Div {
    let initial = name.chars().next().unwrap_or(' ').to_uppercase();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size * 0.28))
        .bg(badge(colour))
        .text_color(rgb(ON_BADGE))
        .text_size(px(size * 0.52))
        .font_weight(FontWeight::BOLD)
        .child(initial.to_string())
}

impl Alibi {
    pub fn project_colour(&self, project: &Project) -> usize {
        let chosen = self.settings.arranged.colours.get(&project.path);
        chosen.copied().unwrap_or_else(|| {
            let mut all = self.world.projects.keys();
            all.position(|id| *id == project.id).unwrap_or(0)
        })
    }

    pub fn is_unfolded(&self, key: &str, usual: bool) -> bool {
        let chosen = self.settings.arranged.open.get(key);
        chosen.copied().unwrap_or(usual)
    }

    pub fn fold(&mut self, key: String, open: bool, cx: &mut Context<Self>) {
        self.change(
            |s| {
                s.arranged.open.insert(key, open);
            },
            cx,
        );
    }

    /// Goes to where an agent can be answered.
    pub fn answer(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        // A decision is answered beside the result, and a question in the middle of the work.
        let decides = self.world.decision(id).is_some();
        let task = self.world.result(id).map(|t| t.id).filter(|_| decides);
        let leads = self
            .world
            .agents
            .get(&id)
            .is_some_and(|a| a.parent_id.is_none());
        match task {
            Some(_) if leads => self.open_work(id, cx),
            Some(task) => self.open_task(task, cx),
            None => self.open_session_of(id, window, cx),
        }
    }

    pub fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<Id> = self.waiting_for_you().iter().map(|a| a.id).collect();
        let at = all.iter().position(|id| Some(*id) == self.answering);
        let next = at.map_or(0, |at| (at + 1) % all.len().max(1));
        if let Some(id) = all.get(next) {
            self.answering = Some(*id);
            self.problem = None;
            self.answer(*id, window, cx);
            // Enter answers, unless a terminal is there to write in.
            if self.terminal.is_none() || self.view != View::Agents {
                // Once the new page has taken the keyboard.
                cx.on_next_frame(window, |this, window, cx| {
                    this.to_answer.focus(window, cx);
                    cx.notify();
                });
            }
        }
    }

    /// Opens whatever matters most of an agent: its question, its result or itself.
    pub fn open_agent(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let queue = self.world.review_queue();
        let task = queue
            .iter()
            .find(|(t, _)| t.agent_id == id)
            .map(|(t, _)| t.id);
        match (self.now_all.standing(id), task) {
            (Standing::Asks | Standing::Decides, _) => self.answer(id, window, cx),
            (s, Some(task)) if s.is_pending() => self.open_task(task, cx),
            _ => self.open_session_of(id, window, cx),
        }
    }

    pub fn show_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.looking_for.take().is_some() {
            self.take_keys(window, cx);
            return cx.notify();
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Session, agent or project"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let heard = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
        self.looking_for = Some((input, heard));
        cx.notify();
    }

    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let waiting = self.waiting_for_you().len();
        let typed = self.looking_for.as_ref().map(|(i, _)| i.read(cx).value());
        let words: Vec<String> = typed
            .unwrap_or_default()
            .to_lowercase()
            .split_whitespace()
            .map(Into::into)
            .collect();
        let sorting = Sorting {
            world: &self.world,
            now: &self.now_all,
            arranged: &self.settings.arranged,
            open: &|id| self.is_open(id),
            at: self.now,
            zone_min: self.zone_min,
            words: &words,
        };
        let groups = sorting.groups();
        let none = groups.is_empty();
        let by = self.settings.arranged.by;
        let filtering = self.looking_for.is_some();

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h_full()
            // Tab goes through the page first: that is where the work is.
            .tab_index(1)
            .tab_group()
            .when(waiting > 0, |d| {
                let text = match waiting {
                    1 => "1 needs you".to_string(),
                    n => format!("{n} need you"),
                };
                d.child(
                    div()
                        .id("waiting")
                        .named(format!("{text}. Go to the next one"), &p)
                        .aria_keyshortcuts("N")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(9.))
                        .mx(px(10.))
                        .mb(px(6.))
                        .px(px(11.))
                        .py(px(8.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .bg(p.warn.opacity(0.15))
                        .hover(|s| s.bg(p.warn.opacity(0.24)))
                        .child(knock(icon("question", 15., p.warn), ("knock", waiting)))
                        .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(text))
                        .child(div().text_size(px(12.)).child("Next"))
                        .child(key_hint(&hint("next_waiting"), &p))
                        .on_click(cx.listener(|this, _, window, cx| this.next_waiting(window, cx))),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .px(px(10.))
                    .pb(px(4.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(
                        Self::tool("by", &format!("Sessions {}", by.label().to_lowercase()), &p)
                            .gap(px(5.))
                            .child(by.label())
                            .child(icon("down", 10., p.muted))
                            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                                this.open_menu(Of::Sorting, e.position(), window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Self::tool("filter", "Filter the sessions", &p)
                            .when(filtering, |d| d.bg(p.select))
                            .child(icon("search", 13., p.muted))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.show_filter(window, cx)),
                            ),
                    )
                    .child(
                        Self::tool("add", "New session", &p)
                            .child(icon("plus", 14., p.muted))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_session(window, cx)),
                            ),
                    ),
            )
            .children(self.looking_for.as_ref().map(|(input, _)| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .pb(px(6.))
                    .child(Input::new(input))
            }))
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .pb(px(12.))
                        .when(self.view == View::Review, |d| {
                            d.child(self.review_list(cx)).child(div().h(px(12.)))
                        })
                        .when(none, |d| {
                            d.child(div().px(px(16.)).py(px(6.)).text_color(p.muted).child(
                                match words.is_empty() {
                                    true => "Your sessions will be here.",
                                    false => "Nothing has those words.",
                                },
                            ))
                        })
                        .children(groups.iter().map(|g| self.group_rows(g, &words, cx)))
                        .overflow_y_scrollbar(),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .child(
                        div().flex_1().child(
                            button("new", "plus", "New session", &hint("new"), false, &p)
                                .w_full()
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.new_session(window, cx)),
                                ),
                        ),
                    ),
            )
    }

    fn tool(id: &'static str, name: &str, p: &Palette) -> Stateful<Div> {
        let hover = p.hover;
        div()
            .id(id)
            .named(name.to_string(), p)
            .flex()
            .items_center()
            .h(px(24.))
            .px(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
    }

    /// The finished work, in the order the keys go through it.
    fn review_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let queue = self.world.review_queue();
        div()
            .child(section("To review", queue.len(), &p))
            .child(self.places.glide(
                "queue",
                div().flex().flex_col(),
                queue.iter().position(|(t, _)| self.task == Some(t.id)),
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
    }

    fn group_rows(&self, g: &Group, words: &[String], cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        // The one on the page is always in sight, also when it has ended.
        let shown = Some(self.view == View::Agents).filter(|on| *on);
        let shown = shown.and(self.terminal.or(self.agent));
        let shown = shown.is_some_and(|id| g.sessions.contains(&self.lead_of(id)));
        let open = !words.is_empty() || self.is_unfolded(&g.key, shown || !g.is_quiet());
        let project = g.project.and_then(|id| self.world.projects.get(&id));
        let id = g.project;
        // Finished work is counted in Review. Here is who needs the user and who is busy.
        let tally = g.tally.iter().copied();
        let tally = tally.filter(|(s, _)| *s <= Standing::Failed || *s == Standing::Working);
        let tally: Vec<_> = tally.filter(|_| id.is_some()).collect();
        let word = match id {
            // Groups by day or state are only a heading.
            None => (g.sessions.len() + g.more).to_string(),
            Some(_) if !tally.is_empty() => tally_words(&tally),
            Some(_) if g.is_quiet() => "quiet".into(),
            Some(_) => String::new(),
        };
        let key = g.key.clone();
        let head = div()
            .id(SharedString::from(g.key.clone()))
            .named(format!("{}, {word}", g.title), &p)
            .aria_expanded(open)
            .group("head")
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .mx(px(8.))
            .px(px(8.))
            .py(roomy(5.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .children(
                project
                    .map(|project| project_badge(&project.name, self.project_colour(project), 21.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(g.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .when(id.is_some(), |d| d.group_hover("head", |s| s.opacity(0.)))
                    .map(|d| match tally.is_empty() {
                        true => d.child(word),
                        false => d.child(tally_marks(&tally, &p)),
                    }),
            )
            .when_some(id, |d, id| {
                d.child(self.dots(("dots-p", id as u64), "head", Of::Project(id), cx))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            this.open_menu(Of::Project(id), e.position, window, cx)
                        }),
                    )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.fold(key.clone(), !open, cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .mb(roomy(8.))
            .child(in_sight(head))
            .when(open, |d| {
                d.children(
                    g.sessions
                        .iter()
                        .map(|id| self.session_rows(*id, words, cx)),
                )
                .when(g.more > 0, |d| {
                    let text = format!("{} earlier", g.more);
                    d.child(
                        self.small_row(("more", id.unwrap_or_default() as u64), &text, false, &p)
                            .child(div().w(px(14.)))
                            .child(text.clone())
                            .text_color(p.muted)
                            .on_click(cx.listener(|this, _, _, cx| this.open_earlier(cx))),
                    )
                })
            })
    }

    /// Opens the menu of a row. It shows when the pointer or the keyboard is on it.
    fn dots(
        &self,
        id: (&'static str, u64),
        group: &'static str,
        of: Of,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let whose = match of {
            Of::Project(id) => self.world.projects.get(&id).map(|p| p.name.clone()),
            Of::Session(id) => self.world.agents.get(&id).map(|a| a.name.clone()),
            Of::Sorting => None,
        };
        let whose = whose.unwrap_or_default();
        let dots = div()
            .id(id)
            .named(format!("More for {whose}"), &p)
            .absolute()
            .right(px(3.))
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .rounded(px(5.))
            .bg(p.select)
            .opacity(0.)
            .group_hover(group, |s| s.opacity(1.))
            .focus(|s| s.opacity(1.))
            .child(icon("more", 14., p.text))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_menu(of, e.position(), window, cx)
            }));
        in_sight(dots)
    }

    fn small_row(
        &self,
        id: impl Into<ElementId>,
        name: &str,
        on: bool,
        p: &Palette,
    ) -> Stateful<Div> {
        let hover = p.hover;
        div()
            .id(id)
            .named(name.to_string(), p)
            .relative()
            .flex()
            .items_center()
            .gap(px(9.))
            .mx(px(8.))
            .px(px(8.))
            .py(roomy(4.5))
            .rounded(px(7.))
            .cursor_pointer()
            .when(on, |r| r.bg(p.select))
            .when(!on, |r| r.hover(move |s| s.bg(hover)))
    }

    /// One session and, under it, the agents that work for it.
    fn session_rows(&self, id: Id, words: &[String], cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(a) = self.world.agents.get(&id) else {
            return div();
        };
        let (crew, rest, busy) = self.now_all.shown(id, |id| {
            let name = self.world.agents.get(&id).map(|a| a.name.to_lowercase());
            name.is_some_and(|name| words.iter().any(|w| name.contains(w)))
        });
        let has_crew = !self.now_all.crew(id).is_empty();
        let (own, family) = (self.now_all.standing(id), self.now_all.family(id));
        let key = format!("s {id}");
        let open =
            has_crew && self.is_unfolded(&key, !words.is_empty() || family <= Standing::Failed);
        let on = match self.view {
            View::Work => self.work == Some(id),
            View::Agents => self.terminal == Some(id) || self.agent == Some(id),
            _ => false,
        };
        let plan = self.world.plan(id);
        let far = self
            .world
            .current_step(id)
            .map_or(plan.len(), |(at, _)| at + 1);
        let speaks = self.now_all.speaks(id);
        // Open, those under it say their part, so its words are about itself.
        let tells = if open { own } else { speaks };
        let context = self.context(id);
        let (word, color) = match tells {
            s if s.is_pending() && s != Standing::Proven => {
                (standing_word(s).to_string(), standing_ink(s, &p))
            }
            Standing::Working if !plan.is_empty() => (format!("{far} of {}", plan.len()), p.muted),
            // The blue mark says it already.
            Standing::Working => (String::new(), p.muted),
            _ if a.state.is_live() => (standing_word(own).into(), p.muted),
            _ => (
                short_ago(a.ended_at.unwrap_or(a.started_at), self.now),
                p.muted,
            ),
        };
        let pinned = self.settings.arranged.pinned.contains(&id);
        let said = context.map(|used| format!(", context {used:.0} % used"));
        let stands = standing_word(speaks);
        let said = said.unwrap_or_default();
        let said = match word.is_empty() || word == stands {
            true => format!("{}, {stands}{said}", a.name),
            false => format!("{}, {stands}, {word}{said}", a.name),
        };
        let row = self
            .small_row(("lead", id as u64), &said, on, &p)
            .group("row")
            .child(standing_mark(speaks, &p))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(a.name.clone()),
            )
            .when(has_crew, |d| {
                let key = key.clone();
                d.child(
                    div()
                        .id(("fold", id as u64))
                        .named(
                            if open {
                                format!("Hide the workers of {}", a.name)
                            } else {
                                format!("Show the workers of {}", a.name)
                            },
                            &p,
                        )
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(16.))
                        .ml(px(-5.))
                        .rounded(px(3.))
                        .hover(|s| s.bg(p.line))
                        .child(icon(if open { "down" } else { "right" }, 11., p.muted))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.fold(key.clone(), !open, cx)
                        })),
                )
            })
            .child(div().flex_1())
            .when(pinned, |d| d.child(icon("pin", 12., p.muted)))
            .children(self.context_ring(id, false, &p))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(color)
                    .group_hover("row", |s| s.opacity(0.))
                    .child(word),
            )
            .child(self.dots(("dots", id as u64), "row", Of::Session(id), cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.open_menu(Of::Session(id), e.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(in_sight(row))
            .when(open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .ml(px(22.))
                        .border_l_1()
                        .border_color(p.line)
                        .children(
                            // In Review the finished ones are in the list above.
                            crew.into_iter()
                                .filter(|w| {
                                    let s = self.now_all.standing(*w);
                                    self.view != View::Review || s.waits() || !s.is_pending()
                                })
                                .map(|w| self.crew_row(w, cx)),
                        )
                        .when(rest > 0, |d| {
                            let text = match busy {
                                _ if !words.is_empty() => format!("{rest} without that word"),
                                n if n == rest => format!("{rest} more, all working"),
                                0 => format!("{rest} more, quiet"),
                                n => format!("{rest} more, {n} working"),
                            };
                            d.child(
                                self.small_row(("rest", id as u64), &text, false, &p)
                                    .ml(px(4.))
                                    .child(standing_mark(
                                        match busy {
                                            0 => Standing::Quiet,
                                            _ => Standing::Working,
                                        },
                                        &p,
                                    ))
                                    .child(div().text_color(p.muted).child(text.clone()))
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.open_work(id, cx)),
                                    ),
                            )
                        }),
                )
            })
    }

    fn crew_row(&self, id: Id, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let standing = self.now_all.standing(id);
        let a = self.world.agents.get(&id);
        let name = a.map(|a| a.name.clone()).unwrap_or_default();
        let task = self.task.and_then(|t| self.world.tasks.get(&t));
        let on = match self.view {
            View::Agents => self.agent == Some(id),
            View::Review => task.is_some_and(|t| t.agent_id == id),
            _ => false,
        };
        let word = match standing {
            Standing::Proven | Standing::Quiet => {
                a.map(|a| short_ago(a.ended_at.unwrap_or(a.started_at), self.now))
            }
            Standing::Working => None,
            s => Some(standing_word(s).to_string()),
        };
        let said = match standing {
            Standing::Working | Standing::Quiet => standing_word(standing),
            s => word.as_deref().unwrap_or(standing_word(s)),
        };
        let row = self
            .small_row(("crew", id as u64), &format!("{name}, {said}"), on, &p)
            .ml(px(4.))
            .child(standing_mark(standing, &p))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .children(word.map(|word| {
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(standing_ink(standing, &p))
                    .child(word)
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.open_agent(id, window, cx)));
        in_sight(row)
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
        let on = self.task == Some(id);
        let hover = p.hover;
        let mark = land(
            verdict_icon(v, 15., &p),
            SharedString::from(format!("{id} {}", verdict_name(v))),
            index,
        );
        // The highlight behind it is drawn by the list.
        let row = div()
            .id(("task", id as u64))
            .named(format!("{}, {}", t.title, verdict_word(v)), &p)
            .flex()
            .gap(px(10.))
            .mx(px(6.))
            .px(px(8.))
            .py(roomy(7.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(!on, |r| r.hover(move |s| s.bg(hover)))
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
                            .child(match self.world.decision(t.agent_id) {
                                Some(_) => div().text_color(p.text).child("Asks you"),
                                None => div().text_color(p.words(v)).child(verdict_word(v)),
                            })
                            .child(ago(t.finished_at.unwrap_or(t.created_at), self.now)),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_task(id, cx)));
        arrive(
            div().child(in_sight(row)),
            ("task-in", id as u64),
            index,
            point(px(-18.), px(0.)),
        )
    }
}
