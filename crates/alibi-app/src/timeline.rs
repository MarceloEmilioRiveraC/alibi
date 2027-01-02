//! What happened, when, and by whom. Drag to move the marker back and see that moment.

use std::ops::Range;

use alibi_core::*;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::Filter;
use crate::app::{Alibi, View};
use crate::strip::*;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

const NAMES: f32 = 262.;
const ROW: f32 = 34.;

pub struct Timeline {
    /// How much time fits on screen.
    pub span: Millis,
    /// Right edge. `None` follows the present.
    pub end: Option<Millis>,
    /// The moment being looked at. `None` is the present.
    pub marker: Option<Millis>,
    pub playing: bool,
    /// When they left the last time that they were away.
    pub away: Option<Millis>,
    /// Everything that happened, and not only the last of it.
    all_news: bool,
    /// As much time as everybody on the page needs.
    whole: bool,
    area: Bounds<Pixels>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            span: 45 * 60_000,
            end: None,
            marker: None,
            playing: false,
            away: None,
            all_news: false,
            whole: false,
            area: Bounds::default(),
        }
    }
}

impl Timeline {
    pub fn range(&self, now: Millis) -> (Millis, Millis) {
        let to = self.end.unwrap_or(now);
        (to - self.span, to)
    }

    fn at(&self, x: Pixels, now: Millis) -> Millis {
        let (from, to) = self.range(now);
        let part = ((x - self.area.left()) / self.area.size.width.max(px(1.))).clamp(0., 1.);
        from + ((to - from) as f32 * part) as Millis
    }

    /// Moves the marker while replaying: one minute of work per second.
    pub fn advance(&mut self, elapsed_ms: Millis, now: Millis) {
        if let (true, Some(m)) = (self.playing, self.marker) {
            let next = m + elapsed_ms * 60;
            (self.marker, self.playing) = if next >= now {
                (None, false)
            } else {
                (Some(next), true)
            };
        }
    }
}

/// Something worth knowing after being away.
struct News {
    at: Millis,
    agent: Id,
    task: Option<Id>,
    what: String,
    look: (&'static str, Hsla),
}

/// Clock time in the user's own zone, without a date library.
fn clock(at: Millis, offset_min: i64) -> String {
    let minutes = (at / 60_000 + offset_min).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

impl Alibi {
    pub fn timeline_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let (from, to) = self.timeline.range(self.now);
        self.rows = self.family_order(Filter::All);
        let old = self.family_order(Filter::Earlier);
        self.rows.extend(
            old.into_iter()
                .filter(|(id, _)| self.world.agents[id].ended_at.is_some_and(|at| at > from)),
        );
        if self.timeline.whole {
            let first = self
                .rows
                .iter()
                .filter_map(|(id, _)| self.world.agents.get(id));
            let first = first.map(|a| a.started_at).min().unwrap_or(self.now);
            // A little room before the first one.
            self.timeline.span = ((self.now - first) * 51 / 50).max(5 * 60_000);
        }
        let marker = self.timeline.marker;
        let zone = self.zone_min;
        let page = window.viewport_size().width - px(self.side_width(window) + NAMES);
        let most = ((page / px(70.)) as i64).clamp(2, 9);
        let step = [1, 2, 5, 10, 15, 30, 60, 120, 240]
            .into_iter()
            .map(|m| m * 60_000)
            .find(|s| (to - from) / s <= most)
            .unwrap_or(480 * 60_000);
        let ticks: Vec<Millis> = (from / step + 1..=to / step).map(|n| n * step).collect();
        let place = move |t: Millis| relative((t - from) as f32 / (to - from) as f32);
        let measured = cx.entity();

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        button(
                            "play",
                            if self.timeline.playing {
                                "close"
                            } else {
                                "play"
                            },
                            if self.timeline.playing {
                                "Stop"
                            } else {
                                "Replay"
                            },
                            "",
                            false,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.replay(cx))),
                    )
                    .child(div().ml(px(6.)).min_w_0().truncate().child(match marker {
                        Some(m) => format!("Looking at {}, {}", clock(m, zone), ago(m, self.now)),
                        None if window.viewport_size().width < px(980.) => {
                            "Drag to go back in time".to_string()
                        }
                        None => "Now. Drag across the tracks to go back in time.".to_string(),
                    }))
                    .when(marker.is_some(), |d| {
                        d.child(
                            button("now", "again", "Back to now", "", false, &p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.timeline.marker = None;
                                    this.timeline.playing = false;
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div().flex().flex_none().gap(px(8.)).children(
                            [
                                ("15 min", 15),
                                ("45 min", 45),
                                ("3 h", 180),
                                ("12 h", 720),
                                ("All", 0),
                            ]
                            .map(|(label, minutes)| {
                                let on = match self.timeline.whole {
                                    true => minutes == 0,
                                    false => self.timeline.span == minutes * 60_000,
                                };
                                div()
                                    .id(label)
                                    .named(label, &p)
                                    .aria_selected(on)
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(p.select))
                                    .when(!on, |d| d.text_color(p.muted).hover(|s| s.bg(p.hover)))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.timeline.whole = minutes == 0;
                                        if minutes > 0 {
                                            this.timeline.span = minutes * 60_000;
                                        }
                                        cx.notify();
                                    }))
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(24.))
                    .pl(px(NAMES))
                    .pr(px(20.))
                    .border_b_1()
                    .border_color(p.line)
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .children(ticks.iter().map(|t| {
                                div()
                                    .absolute()
                                    .left(place(*t))
                                    .ml(px(-16.))
                                    .whitespace_nowrap()
                                    .child(clock(*t, zone))
                            })),
                    ),
            )
            .child(
                div()
                    .id("tracks")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(NAMES))
                            .right(px(20.))
                            .child(
                                canvas(
                                    move |area, _, cx| {
                                        measured.update(cx, |this, _| this.timeline.area = area)
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .children(ticks.iter().map(|t| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(place(*t))
                                    .w(px(1.))
                                    .bg(p.line.opacity(0.55))
                            })),
                    )
                    .child(
                        uniform_list("rows", self.rows.len(), cx.processor(Self::tracks))
                            .track_scroll(&self.agents_scroll)
                            .size_full(),
                    )
                    .when_some(marker, |d, m| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(NAMES))
                                .right(px(20.))
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .left(place(m.clamp(from, to)))
                                        .bg(p.ground.opacity(0.62))
                                        .border_l_2()
                                        .border_color(p.text),
                                ),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.move_marker(e.position, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            this.move_marker(e.position, cx);
                        }
                    })),
            )
            .child(self.news(from, marker.unwrap_or(self.now), window, cx))
            .child(self.moment(marker.unwrap_or(self.now), cx))
    }

    /// The arrows move through the time, a sixtieth of the page each.
    pub fn step_time(&mut self, by: i64, cx: &mut Context<Self>) {
        if self.view != View::Timeline {
            return;
        }
        let (from, to) = self.timeline.range(self.now);
        let at = self.timeline.marker.unwrap_or(to) + by * self.timeline.span / 60;
        self.timeline.playing = false;
        self.timeline.marker = (at < to - 1_000).then_some(at.max(from));
        cx.notify();
    }

    /// What was asked, failed, was finished or accepted in that time, the last one first.
    fn news_between(&self, from: Millis, to: Millis, p: &Palette) -> Vec<News> {
        let mut all = Vec::new();
        let within = |at: &Millis| (from..=to).contains(at);
        for (id, _) in &self.rows {
            let events = self.world.events(*id);
            let first = events.partition_point(|e| e.at < from);
            for e in events[first..].iter().take_while(|e| e.at <= to) {
                if e.kind == EventKind::Waiting {
                    all.push(News {
                        at: e.at,
                        agent: *id,
                        task: None,
                        what: format!("asked you: {}", e.summary),
                        look: ("question", p.warn),
                    });
                }
            }
        }
        for t in self.world.tasks.values() {
            if t.finished_at.is_none_or(|at| at < from) {
                continue;
            }
            let mut add = |at, what, look| {
                all.push(News {
                    at,
                    agent: t.agent_id,
                    task: Some(t.id),
                    what,
                    look,
                })
            };
            if let Some(at) = t.finished_at.filter(within) {
                let v = self.world.verdict(t);
                let (how, look) = match v {
                    _ if self.world.claims(t.id).is_empty() && !self.world.edited(t) => {
                        ("", ("ring", p.muted))
                    }
                    Verdict::Proven => (", proven", (verdict_name(v), p.verdict(v))),
                    Verdict::Failed => (", and a check failed", (verdict_name(v), p.verdict(v))),
                    Verdict::Outdated => (
                        ", and the code changed later",
                        (verdict_name(v), p.verdict(v)),
                    ),
                    Verdict::Unproven => (", without evidence", (verdict_name(v), p.verdict(v))),
                };
                add(
                    at,
                    format!("finished \u{201c}{}\u{201d}{how}", t.title),
                    look,
                );
            }
            if let Some(at) = t.sent_back_at().filter(within) {
                let what = format!("\u{201c}{}\u{201d} was sent back", t.title);
                add(at, what, ("back", p.muted));
            }
            if let Some(at) = t.accepted_at().filter(within) {
                let v = t.accepted_as().unwrap_or_else(|| self.world.verdict(t));
                let (how, color) = match v {
                    Verdict::Proven => (String::new(), p.good),
                    v => (format!(", {}", verdict_word(v).to_lowercase()), p.warn),
                };
                let what = format!("\u{201c}{}\u{201d} was accepted{how}", t.title);
                add(at, what, ("seal", color));
            }
            for claim in self.world.claims(t.id) {
                for e in self.world.evidence(claim.id) {
                    if !e.passed && e.kind != EvidenceKind::Note && within(&e.created_at) {
                        let what = format!("a check failed: {}", e.summary);
                        add(e.created_at, what, ("failed", p.bad));
                    }
                }
            }
        }
        all.sort_by_key(|n| std::cmp::Reverse(n.at));
        all
    }

    /// How many of the agents on the page worked and waited at that moment.
    fn busy_at(&self, at: Millis) -> (usize, usize) {
        let (mut working, mut waiting) = (0, 0);
        for (id, _) in &self.rows {
            let events = self.world.events(*id);
            let last = events.partition_point(|e| e.at <= at).checked_sub(1);
            let ended = self.world.agents[id].ended_at.is_some_and(|end| end <= at);
            let asked = self
                .world
                .decision(*id)
                .and_then(|_| self.world.result(*id));
            if asked.is_some_and(|t| t.finished_at.is_some_and(|end| end <= at)) {
                waiting += 1;
                continue;
            }
            match last.map(|i| events[i].kind).filter(|_| !ended) {
                None | Some(EventKind::Done | EventKind::Error) => {}
                Some(EventKind::Waiting) => waiting += 1,
                Some(_) => working += 1,
            }
        }
        (working, waiting)
    }

    /// The answer to "what happened while I was away?", up to the moment that is looked at.
    fn news(
        &self,
        from: Millis,
        at: Millis,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let all = self.news_between(from, at, &p);
        let fits = match window.viewport_size().height {
            h if h < px(620.) => 2,
            h if h < px(900.) => 5,
            _ => 8,
        };
        let (working, waiting) = self.busy_at(at);
        let mut then = vec![format!("{working} working")];
        if waiting > 0 {
            then.push(format!("{waiting} waiting for you"));
        }
        let more = all.len().saturating_sub(fits);
        let open = self.timeline.all_news && more > 0;
        // Between what they saw and what they did not.
        let away = self.timeline.away.map(|left| {
            let new = all.iter().take_while(|n| n.at > left).count();
            (new, format!("You left at {}", clock(left, self.zone_min)))
        });
        let shown = if open { all.len().min(300) } else { fits };
        let tall = window.viewport_size().height * 0.4;
        let quiet = all.is_empty();
        let rows = all.into_iter().take(shown).enumerate().map(|(i, n)| {
            let name = self.world.agents.get(&n.agent).map(|a| a.name.clone());
            let name = name.unwrap_or_default();
            let (agent, task) = (n.agent, n.task);
            let row = div()
                .id(("news", i))
                .named(format!("{name} {}, {}", n.what, ago(n.at, self.now)), &p)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(
                    div()
                        .w(px(40.))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(clock(n.at, self.zone_min)),
                )
                .child(icon(n.look.0, 14., n.look.1))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(200.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(name),
                )
                .child(div().flex_1().min_w_0().truncate().child(n.what))
                .on_click(cx.listener(move |this, _, window, cx| match task {
                    Some(task) => this.open_task(task, cx),
                    None => this.open_agent(agent, window, cx),
                }));
            let left = away.as_ref().filter(|(new, _)| *new == i && i > 0);
            let left = left.map(|(_, text)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child(text.clone())
                    .child(div().flex_1().h(px(1.)).bg(p.info.opacity(0.35)))
            });
            div().flex_none().children(left).child(in_sight(row))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(8.))
            .py(px(8.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .px(px(8.))
                    .pb(px(4.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(
                        match self.timeline.marker {
                            Some(at) => format!("What happened until {}", clock(at, self.zone_min)),
                            None => "What happened".to_string(),
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.muted)
                            .child(then.join(", ")),
                    )
                    .when(more > 0, |d| {
                        d.child(
                            div()
                                .id("all-news")
                                .named(
                                    if open {
                                        "Show fewer"
                                    } else {
                                        "Show all of them"
                                    },
                                    &p,
                                )
                                .px(px(6.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .text_color(p.muted)
                                .hover(|s| s.bg(p.hover).text_color(p.text))
                                .child(match open {
                                    true => "Show fewer".to_string(),
                                    false => format!("Show {more} before these"),
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.timeline.all_news ^= true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(quiet, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .text_color(p.muted)
                        .child("Nobody asked, finished or failed in this time."),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(open, |d| d.h(tall))
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
    }

    fn move_marker(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if at.x < self.timeline.area.left() {
            return;
        }
        let t = self.timeline.at(at.x, self.now);
        self.timeline.playing = false;
        self.timeline.marker = (self.now - t > 2_000).then_some(t);
        let row = ((at.y - self.timeline.area.top()) / px(ROW)) as usize;
        if let Some((id, _)) = self.rows.get(row) {
            self.agent = Some(*id);
        }
        cx.notify();
    }

    pub fn replay(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.timeline;
        t.playing = !t.playing;
        if t.playing && t.marker.is_none() {
            t.marker = Some(
                t.range(self.now).0.max(
                    self.world
                        .agents
                        .values()
                        .map(|a| a.started_at)
                        .min()
                        .unwrap_or(0),
                ),
            );
        }
        cx.notify();
    }

    fn tracks(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = palette(cx);
        let (from, to) = self.timeline.range(self.now);
        range
            .filter_map(|i| {
                let (id, depth) = *self.rows.get(i)?;
                let a = self.world.agents.get(&id)?;
                Some(
                    div()
                        .flex()
                        .w_full()
                        .items_center()
                        .h(px(ROW))
                        .pr(px(20.))
                        .when(self.agent == Some(id), |d| d.bg(p.hover))
                        .child(
                            div()
                                .id(("name", id as u64))
                                .named(format!("Open {}", a.name), &p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_agent(id, window, cx)
                                }))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .h_full()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(9.))
                                .w(px(NAMES))
                                .pl(px(16. + 16. * depth as f32))
                                .pr(px(14.))
                                .child(self.mark_of(a, &p))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(if depth == 0 {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(a.name.clone()),
                                ),
                        )
                        .child(
                            strip(bars(self.world.events(id), from, to, self.now), from, to, p)
                                .flex_1()
                                .h(px(20.)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// What each agent was doing at that moment, for the picked track.
    fn moment(&self, at: Millis, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let agent = self.agent.and_then(|id| self.world.agents.get(&id));
        let step = agent.and_then(|a| {
            let events = self.world.events(a.id);
            events
                .partition_point(|e| e.at <= at)
                .checked_sub(1)
                .map(|i| &events[i])
        });
        let legend = [
            ("Read", EventKind::Read),
            ("Edit", EventKind::Edit),
            ("Command", EventKind::Run),
            ("Waiting for you", EventKind::Waiting),
        ];
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .h(px(42.))
            .px(px(16.))
            .border_t_1()
            .border_color(p.line)
            .bg(p.sheet)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(match (agent, step) {
                        (Some(a), Some(s)) => {
                            format!("{}: {}", a.name, self.short_path(&s.summary))
                        }
                        (Some(a), None) => format!("{} had not started", a.name),
                        _ => "Pick a track to see what it was doing".to_string(),
                    }),
            )
            .children(legend.map(|(label, kind)| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    // As it is in the tracks, where reading is low.
                    .child(
                        div().size(px(9.)).flex().items_end().child(
                            div()
                                .w_full()
                                .rounded(px(2.))
                                .bg(p.event(kind))
                                .h(match kind {
                                    EventKind::Read => px(4.),
                                    _ => px(9.),
                                }),
                        ),
                    )
                    .child(label)
            }))
    }
}
