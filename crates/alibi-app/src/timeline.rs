//! What happened, when, and by whom. Drag to move the marker back and see that moment.

use std::ops::Range;

use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::Filter;
use crate::app::Alibi;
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
    area: Bounds<Pixels>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            span: 45 * 60_000,
            end: None,
            marker: None,
            playing: false,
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
        let marker = self.timeline.marker;
        let zone = self.zone_min;
        let step = [1, 2, 5, 10, 15, 30, 60, 120, 240]
            .into_iter()
            .map(|m| m * 60_000)
            .find(|s| (to - from) / s <= 9)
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
                    .children(
                        [("15 min", 15), ("45 min", 45), ("3 h", 180), ("12 h", 720)].map(
                            |(label, minutes)| {
                                let on = self.timeline.span == minutes * 60_000;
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
                                        this.timeline.span = minutes * 60_000;
                                        cx.notify();
                                    }))
                            },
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
            .child(self.moment(marker.unwrap_or(self.now), cx))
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
