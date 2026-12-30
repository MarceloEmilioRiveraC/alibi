//! Where you are and how to go back. Every way of moving ends in the same few fields, so the
//! window only compares where it is with where it was.

use alibi_core::Id;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

const LONGEST: usize = 50;

#[derive(Clone, Copy, Default)]
struct Spot {
    view: Option<View>,
    /// The work, the task or the terminal that is open in that view.
    open: Option<Id>,
    /// The agent picked in the list. Picking another is not going anywhere.
    agent: Option<Id>,
}

impl PartialEq for Spot {
    fn eq(&self, other: &Self) -> bool {
        (self.view, self.open) == (other.view, other.open)
    }
}

#[derive(Default)]
pub struct Trail {
    here: Spot,
    back: Vec<Spot>,
    forward: Vec<Spot>,
}

impl Alibi {
    fn spot(&self) -> Spot {
        Spot {
            view: Some(self.view),
            open: match self.view {
                View::Work => self.work,
                View::Review => self.task,
                View::Agents => self.terminal,
                View::Timeline | View::Browser => None,
            },
            agent: self.agent,
        }
    }

    /// Notes a move, whoever made it.
    pub fn follow(&mut self) {
        let now = self.spot();
        let moved = now != self.trail.here && self.trail.here.view.is_some();
        // A review fills in its first task by itself, which is not a place left behind.
        let filled = self.trail.here.view == now.view
            && now.view == Some(View::Review)
            && self.trail.here.open.is_none();
        if moved && !filled {
            self.trail.back.push(self.trail.here);
            if self.trail.back.len() > LONGEST {
                self.trail.back.remove(0);
            }
            self.trail.forward.clear();
        }
        self.trail.here = now;
    }

    /// Whether there still is something to see there.
    fn stands(&self, spot: &Spot) -> bool {
        match (spot.view, spot.open) {
            (Some(View::Review), Some(task)) => {
                let task = self.world.tasks.get(&task);
                task.is_some_and(|t| t.reviewed_at.is_none())
            }
            (Some(View::Agents), Some(session)) => self.live.contains_key(&session),
            (Some(View::Work), Some(lead)) => self.world.agents.contains_key(&lead),
            _ => true,
        }
    }

    pub fn go(&mut self, way: isize, cx: &mut Context<Self>) {
        loop {
            let from = if way < 0 {
                &mut self.trail.back
            } else {
                &mut self.trail.forward
            };
            let Some(to) = from.pop() else { return };
            if !self.stands(&to) || to == self.trail.here {
                continue;
            }
            self.put_aside(cx);
            let left = self.trail.here;
            if way < 0 {
                self.trail.forward.push(left);
            } else {
                self.trail.back.push(left);
            }
            self.trail.here = to;
            self.view = to.view.unwrap_or(View::Work);
            self.agent = to.agent.or(self.agent);
            match self.view {
                View::Work => self.work = to.open,
                View::Review => {
                    self.task = to.open;
                    self.claim = 0;
                    self.run = 0;
                    self.line = None;
                }
                View::Agents => self.terminal = to.open,
                View::Timeline | View::Browser => {}
            }
            return cx.notify();
        }
    }

    /// A tab goes to the top of its view; pressing it again leaves what was open in it.
    pub fn open_tab(&mut self, view: View, cx: &mut Context<Self>) {
        match view {
            View::Work => self.work = None,
            View::Agents if self.view == view => self.terminal = None,
            _ => {}
        }
        self.show(view, cx);
    }

    pub fn trail_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let arrow = |id: &'static str, way: isize, any: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .named(if way < 0 { "Back" } else { "Forward" }, &p)
                .tab_stop(any)
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(6.))
                .child(icon(
                    id,
                    15.,
                    if any { p.text } else { p.muted.opacity(0.5) },
                ))
                .when(any, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.go(way, cx)))
                })
        };
        let named = |id: Id| self.world.agents.get(&id).map(|a| a.name.clone());
        let task = self.task.and_then(|id| self.world.tasks.get(&id));
        // The session it hangs from, and what is open inside it.
        let (lead, last) = match self.view {
            View::Work => (None, self.work.and_then(named)),
            View::Review => (
                task.map(|t| self.lead_of(t.agent_id)),
                task.map(|t| t.title.clone()),
            ),
            View::Agents => match self.terminal {
                Some(id) => (Some(id), Some("Session".to_string())),
                None => {
                    let picked = self.agent.filter(|id| self.lead_of(*id) != *id);
                    (
                        self.agent.map(|id| self.lead_of(id)),
                        picked.and_then(named),
                    )
                }
            },
            View::Timeline | View::Browser => (None, None),
        };
        // A task named like its session would only say the same twice.
        let last = last.filter(|name| lead.and_then(named).as_ref() != Some(name));
        let between = || {
            div()
                .flex_none()
                .child(icon("right", 11., p.muted.opacity(0.7)))
        };
        let view = self.view;
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .gap(px(2.))
            .h(px(36.))
            .px(px(10.))
            .text_size(px(12.))
            .text_color(p.muted)
            .child(arrow("left", -1, !self.trail.back.is_empty(), cx))
            .child(arrow("right", 1, !self.trail.forward.is_empty(), cx))
            .child(
                div()
                    .id("top")
                    .named(view.label(), &p)
                    .ml(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.text))
                    .when(lead.is_none() && last.is_none(), |d| d.text_color(p.text))
                    .child(view.label())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_tab(view, cx))),
            )
            .gap(px(6.))
            .when_some(
                lead.and_then(|id| Some((id, named(id)?))),
                |d, (id, name)| {
                    d.child(between()).child(
                        div()
                            .id("lead")
                            .named(name.clone(), &p)
                            .max_w(px(260.))
                            .truncate()
                            .cursor_pointer()
                            .hover(|s| s.text_color(p.text))
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx))),
                    )
                },
            )
            .when_some(last, |d, last| {
                d.child(between())
                    .child(div().min_w_0().truncate().text_color(p.text).child(last))
            })
    }
}
