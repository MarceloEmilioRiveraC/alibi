//! The bars around the content: title, views, window buttons, servers and usage.

use alibi_core::{Id, Millis};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::Filter;
use crate::app::{Alibi, View};
use crate::keys::hint;
use crate::prefs::Page;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// From here a limit is worth a colour, and when it comes back.
pub const NEAR: f32 = 80.;

/// Milliseconds from which a server is slow to answer.
const SLOW: u32 = 500;

/// How full something is, as a small bar.
pub fn meter(percent: f32, wide: f32, color: Hsla, p: &Palette) -> Div {
    let part = (percent / 100.).clamp(0., 1.);
    div()
        .flex_none()
        .w(px(wide))
        .h(px(4.))
        .rounded_full()
        .bg(p.muted.opacity(0.3))
        .child(div().h_full().w(relative(part)).rounded_full().bg(color))
}

/// The same as a ring, for where a bar does not fit.
fn ring(percent: f32, side: f32, color: Hsla, p: &Palette) -> Canvas<()> {
    // A whole turn ends where it begins, and an arc like that is not drawn.
    let part = (percent / 100.).clamp(0., 0.999);
    let (track, wide) = (p.muted.opacity(0.28), px(2.));
    let drawn = canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let radius = area.size.width / 2.;
            window.paint_quad(quad(
                area,
                radius,
                transparent_black(),
                wide,
                track,
                BorderStyle::Solid,
            ));
            if part <= 0. {
                return;
            }
            let (middle, reach) = (area.center(), radius - wide / 2.);
            let turn = part * std::f32::consts::TAU;
            let end = point(middle.x + reach * turn.sin(), middle.y - reach * turn.cos());
            let mut arc = PathBuilder::stroke(wide);
            arc.move_to(point(middle.x, middle.y - reach));
            arc.arc_to(point(reach, reach), px(0.), part > 0.5, true, end);
            if let Ok(arc) = arc.build() {
                window.paint_path(arc, color);
            }
        },
    );
    drawn.size(px(side)).flex_none()
}

impl Alibi {
    /// How full the memory of a session that is open is, if its program says.
    pub fn context(&self, id: Id) -> Option<f32> {
        let used = self.world.usage(id).context_percent?;
        // Some models report more than there is, for a moment.
        self.is_open(id).then_some(used.min(100.))
    }

    /// The same as a small ring, with the number beside it or when the pointer is on it. It
    /// takes a colour only when it is about to matter.
    pub fn context_ring(&self, id: Id, number: bool, p: &Palette) -> Option<Stateful<Div>> {
        let used = self.context(id)?;
        let near = used >= NEAR;
        let color = if near { p.warn } else { p.muted };
        let mut text = format!("Context {used:.0} % used");
        if near {
            text = format!("{text}. {}", crate::agents::NEARLY_FULL);
        }
        let text = SharedString::from(text);
        Some(
            div()
                .id(("context", id as u64))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .text_size(px(12.))
                .text_color(if near { p.text } else { p.muted })
                .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
                .child(ring(used, 12., color, p))
                .when(number || near, |d| d.child(format!("{used:.0} %"))),
        )
    }

    pub fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut views = View::ALL.to_vec();
        views.extend(self.web.is_some().then_some(View::Browser));
        let side = self.side_width(window) > 0.;
        // Large text in a narrow window: words go before buttons do.
        let cramped = window.viewport_size().width < px(740.);
        let waiting = self.waiting_for_you().len();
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
                    .flex_none()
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
            .tab_index(2)
            .tab_group()
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .flex_none()
                    .map(|d| match side && !cramped {
                        true => d.w(px(self.settings.side)),
                        false => d.pr(px(12.)),
                    })
                    .h_full()
                    .pl(px(14.))
                    .child(icon("mark", 18., p.mark))
                    .when(!cramped, |d| {
                        d.child(
                            div()
                                .font_family(DISPLAY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(16.))
                                .child("Alibi"),
                        )
                    })
                    .when(!self.tiny, |d| {
                        d.child(div().ml(px(4.)).text_color(p.muted).child(project))
                    }),
            )
            .when(!side, |d| {
                d.child(
                    div()
                        .id("show-side")
                        .named("Show the sidebar", &p)
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .mr(px(6.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon("side", 16., p.muted))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_side(cx))),
                )
                // The sidebar would say it.
                .when(waiting > 0, |d| {
                    d.child(
                        div()
                            .id("title-waiting")
                            .named(format!("{waiting} need you. Go to the next one"), &p)
                            .occlude()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(26.))
                            .px(px(9.))
                            .mr(px(8.))
                            .rounded(px(7.))
                            .bg(p.warn.opacity(0.15))
                            .hover(|s| s.bg(p.warn.opacity(0.24)))
                            .cursor_pointer()
                            .child(icon("question", 14., p.warn))
                            .child(waiting.to_string())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.next_waiting(window, cx)),
                            ),
                    )
                })
            })
            .child(self.places.glide(
                "views",
                // The buttons of the window never give way. The tabs do.
                div().flex().h_full().min_w_0().overflow_hidden(),
                views.iter().position(|v| *v == self.view),
                |line, at| {
                    line.w(at.size.width)
                        .h(at.size.height)
                        .border_b_2()
                        .border_color(p.text)
                },
                views.clone().into_iter().map(|view| {
                    let on = self.view == view;
                    let total = match view {
                        View::Work => 0,
                        View::Review => self.world.review_queue().len(),
                        View::Agents => self.family_order(Filter::All).len(),
                        View::Timeline | View::Browser => 0,
                    };
                    div()
                        .id(view.label())
                        .named(view.label(), &p)
                        .role(Role::Tab)
                        .aria_selected(on)
                        .occlude()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap(px(7.))
                        .h_full()
                        .px(px(if cramped { 8. } else { 13. }))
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
                        .when(view == View::Browser, |t| {
                            t.child(
                                div()
                                    .id("close-page")
                                    .named("Close the browser", &p)
                                    .p(px(3.))
                                    .rounded(px(5.))
                                    .hover(|s| s.bg(p.hover))
                                    .child(icon("close", 11., p.muted))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.stop_browsing(cx);
                                    })),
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
                    .flex_none()
                    .h(px(28.))
                    .pl(px(if cramped { 7. } else { 10. }))
                    .pr(px(if cramped { 7. } else { 5. }))
                    .mr(px(if cramped { 6. } else { 12. }))
                    .rounded(px(7.))
                    .bg(p.hover)
                    .hover(|s| s.bg(p.select))
                    .cursor_pointer()
                    .text_color(p.muted)
                    .child(icon("search", 14., p.muted))
                    .when(!cramped, |d| {
                        d.child(div().pr(px(28.)).child("Find or run"))
                            .child(key_hint(&hint("find"), &p))
                    })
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
                    .flex_none()
                    .size(px(28.))
                    .mr(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon("gear", 16., p.muted))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(Page::Looks, window, cx)
                    })),
            )
            .child(control("min", WindowControlArea::Min, "min", "Minimize"))
            .child(control(
                "max",
                WindowControlArea::Max,
                if window.is_maximized() {
                    "restore"
                } else {
                    "max"
                },
                if window.is_maximized() {
                    "Restore"
                } else {
                    "Maximize"
                },
            ))
            .child(control("close", WindowControlArea::Close, "close", "Close"))
    }

    /// "at 14:05", or with the day when it is not today.
    pub fn clock(&self, at: Millis) -> String {
        let local = |at: Millis| at + self.zone_min * 60_000;
        let (day, minutes) = (
            local(at).div_euclid(86_400_000) - local(self.now).div_euclid(86_400_000),
            local(at).rem_euclid(86_400_000) / 60_000,
        );
        let hour = format!("{:02}:{:02}", minutes / 60, minutes % 60);
        match day {
            0 => format!("at {hour}"),
            1 => format!("tomorrow at {hour}"),
            n => format!("in {n} days"),
        }
    }

    /// Nothing at all while there is nothing to tell.
    pub fn status_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let wide = window.viewport_size().width;
        let tight = wide < px(1000.);
        let many = self.told_accounts().len() > 3;
        let crowded = wide < px(if many { 1500. } else { 1250. });
        let limits = self.draw_limits(tight, wide >= px(1500.), &p, cx);
        let visiting = self.others.visiting(self.now);
        if self.world.servers.is_empty() && limits.is_none() && visiting.is_none() {
            return None;
        }
        // One that stopped is news. The others only say that all is well.
        let mut servers: Vec<_> = self.world.servers.values().collect();
        servers.sort_by_key(|s| s.healthy);
        // Where they do not fit, a name that is cut says less than how many there are.
        let well = servers.iter().filter(|s| s.healthy).count();
        let down = well < servers.len();
        let well = (crowded && well > 1).then(|| {
            servers.retain(|s| !s.healthy);
            format!("{well} servers running")
        });
        // In the narrowest window only the news is left.
        let well = well.filter(|_| !(tight && down));
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(18.))
            .h(px(30.))
            .px(px(14.))
            .tab_index(3)
            .tab_group()
            .text_size(px(12.))
            .text_color(p.muted)
            // In a narrow window the servers give way.
            .child(
                div()
                    .flex()
                    .flex_auto()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(18.))
                    .children(well.map(|text| div().flex_none().child(text)))
                    .children(servers.into_iter().take(6).map(|s| {
                        let color = if s.healthy { p.muted } else { p.bad };
                        let detail = match (s.healthy, s.latency_ms, s.stopped_at) {
                            // How fast it answers is news only when it is slow.
                            (true, Some(ms), _) if ms >= SLOW => format!(":{}, {ms} ms", s.port),
                            (true, ..) => format!(":{}", s.port),
                            (_, _, Some(_)) if tight => "stopped".to_string(),
                            (_, _, Some(at)) => format!("stopped {}", ago(at, self.now)),
                            _ => format!(":{}, no answer", s.port),
                        };
                        div()
                            .min_w(px(22.))
                            .when(!s.healthy, |d| d.flex_none())
                            .id(("server", s.port as usize))
                            .named(format!("Open {}, {detail}", s.name), &p)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(p.text))
                            .on_click(cx.listener({
                                let place = format!("http://localhost:{}", s.port);
                                move |this, _, window, cx| {
                                    if !this.is_demo() {
                                        this.browse(Some(&place), window, cx);
                                    }
                                }
                            }))
                            .child(icon("server", 13., color))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{} {detail}", s.name)),
                            )
                    })),
            )
            .children(visiting.filter(|_| !crowded).map(|text| {
                div()
                    .id("visiting")
                    .min_w_0()
                    .truncate()
                    .named(text.clone(), &p)
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.text))
                    .child(text)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(Page::Others, window, cx)
                    }))
            }))
            .children(limits);
        Some(bar)
    }
}
