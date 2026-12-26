//! The bars around the content: title, views, window buttons, servers and usage.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

impl Alibi {
    pub fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let project = match self.world.projects.len() {
            0 => String::new(),
            1 => self
                .world
                .projects
                .values()
                .map(|p| p.name.clone())
                .collect(),
            n => format!("{n} projects"),
        };
        let control =
            |id: &'static str, area: WindowControlArea, name: &'static str, label: &'static str| {
                let close = area == WindowControlArea::Close;
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .window_control_area(area)
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.))
                    .h_full()
                    .hover(move |s| s.bg(if close { rgb(0xc42b1c).into() } else { p.hover }))
                    .child(icon(name, 16., p.text))
            };
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(44.))
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .w(px(crate::sidebar::WIDTH))
                    .h_full()
                    .pl(px(14.))
                    .child(icon("mark", 18., p.mark))
                    .child(
                        div()
                            .font_family(DISPLAY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child("Alibi"),
                    )
                    .child(div().ml(px(4.)).text_color(p.muted).child(project)),
            )
            .child(self.places.glide(
                "views",
                div().flex().h_full(),
                View::ALL.iter().position(|v| *v == self.view),
                |line, at| {
                    line.w(at.size.width)
                        .h(at.size.height)
                        .border_b_2()
                        .border_color(p.text)
                },
                View::ALL.map(|view| {
                    let on = self.view == view;
                    let total = match view {
                        View::Work => 0,
                        View::Review => self.world.review_queue().len(),
                        View::Agents => self
                            .world
                            .agents
                            .values()
                            .filter(|a| self.is_demo() || a.state.is_live())
                            .count(),
                        View::Timeline => 0,
                    };
                    div()
                        .id(view.label())
                        .named(view.label(), &p)
                        .role(Role::Tab)
                        .aria_selected(on)
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .h_full()
                        .px(px(13.))
                        .cursor_pointer()
                        .text_color(if on { p.text } else { p.muted })
                        .hover(|s| s.text_color(p.text))
                        .font_weight(if on {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(view.label())
                        .when(total > 0, |t| {
                            t.child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(p.muted)
                                    .child(total.to_string()),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.open_tab(view, cx)))
                        .into_any_element()
                }),
            ))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .id("search")
                    .named("Find or run", &p)
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .mr(px(12.))
                    .rounded(px(7.))
                    .bg(p.hover)
                    .hover(|s| s.bg(p.select))
                    .cursor_pointer()
                    .text_color(p.muted)
                    .child(icon("search", 14., p.muted))
                    .child(div().pr(px(28.)).child("Find or run"))
                    .child(key_hint("Ctrl K", &p))
                    .on_click(cx.listener(|this, _, window, cx| this.find_or_run(window, cx))),
            )
            .child(
                div()
                    .id("settings")
                    .named("Settings", &p)
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .mr(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("gear", 16., p.muted))
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
            )
            .child(control("min", WindowControlArea::Min, "min", "Minimize"))
            .child(control(
                "max",
                WindowControlArea::Max,
                if window.is_maximized() { "file" } else { "max" },
                if window.is_maximized() {
                    "Restore"
                } else {
                    "Maximize"
                },
            ))
            .child(control("close", WindowControlArea::Close, "close", "Close"))
    }

    /// Nothing at all while there is nothing to tell.
    pub fn status_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let usage = self
            .world
            .agents
            .values()
            .filter(|a| a.parent_id.is_none())
            .map(|a| self.world.usage(a.id))
            .next();
        let limits = usage.and_then(|u| Some((u.five_hour_percent?, u.seven_day_percent?)));
        let visiting = self.others.visiting(self.now);
        if self.world.servers.is_empty() && limits.is_none() && visiting.is_none() {
            return None;
        }
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(18.))
            .h(px(30.))
            .px(px(14.))
            .text_size(px(12.))
            .text_color(p.muted)
            .children(self.world.servers.values().take(6).map(|s| {
                let color = if s.healthy { p.muted } else { p.bad };
                let detail = match (s.healthy, s.latency_ms, s.stopped_at) {
                    (true, Some(ms), _) => format!(":{}, {ms} ms", s.port),
                    (_, _, Some(at)) => format!("stopped {}", ago(at, self.now)),
                    _ => format!(":{}, no answer", s.port),
                };
                div()
                    .id(("server", s.port as usize))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.text))
                    .child(icon("server", 13., color))
                    .child(s.name.clone())
                    .child(detail)
            }))
            .child(div().flex_1())
            .children(visiting.map(|text| {
                div()
                    .id("visiting")
                    .named(text.clone(), &p)
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.text))
                    .child(text)
                    .on_click(cx.listener(|this, _, _, cx| this.open_others(cx)))
            }))
            .when_some(limits, |bar, (five, week)| {
                bar.child(format!("5 hour limit {five:.0}%"))
                    .child(format!("Weekly limit {week:.0}%"))
            });
        Some(bar)
    }
}
