//! The work of a whole crew at a glance: one thin thread for each agent, all on the same clock.
//! Where the colours change together, something happened.

use std::rc::Rc;
use std::sync::Arc;

use alibi_core::{Task, *};
use alibi_recorder::Film;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::motion::{arrive, draw_strip, rise, together};
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;
use crate::work::steps_bar;

/// How many pieces the time is cut in, at most.
const SLOTS: i64 = 84;
/// Threads of one session. The rest is a number.
const THREADS: usize = 40;
const MINUTE: Millis = 60_000;

/// What an agent did most in a stretch of time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did {
    Read,
    Run,
    Edit,
    Wait,
}

/// The stretch of time all the threads share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub from: Millis,
    pub to: Millis,
    slot: Millis,
}

impl Span {
    /// Slots are cut at the same moments whatever time it is now, so threads do not flicker.
    pub fn new(from: Millis, to: Millis) -> Self {
        let from = from.clamp(to - 60 * MINUTE, to - 10 * MINUTE);
        let slot = ((to - from) / SLOTS).div_euclid(5_000) * 5_000 + 5_000;
        Self {
            from: from.div_euclid(slot) * slot,
            to,
            slot,
        }
    }

    fn place(&self, at: Millis) -> f32 {
        (at - self.from) as f32 / (self.to - self.from).max(1) as f32
    }
}

/// A piece of a thread: from where to where, as parts of the whole, and what was done.
type Piece = (f32, f32, Did);

/// One agent as a few coloured pieces, however many steps it took.
pub fn thread(events: &[Event], span: Span, now: Millis) -> Vec<Piece> {
    let count = ((span.to - span.from) / span.slot + 1) as usize;
    let mut slots = vec![[0_i64; 4]; count];
    let first = events
        .partition_point(|e| e.at < span.from)
        .saturating_sub(1);
    let events = &events[first..];
    for (i, e) in events.iter().enumerate() {
        let next = events.get(i + 1).map(|n| n.at);
        let (did, weight) = match e.kind {
            EventKind::Waiting => (Did::Wait, 2),
            // Changing files is short and matters most.
            EventKind::Edit => (Did::Edit, 2),
            EventKind::Run => (Did::Run, 1),
            EventKind::Read | EventKind::Prompt => (Did::Read, 1),
            EventKind::Done | EventKind::Error => continue,
        };
        let until = match (e.duration_ms, next) {
            (0, Some(next)) if e.kind == EventKind::Waiting => next,
            (0, Some(_)) => e.at,
            (0, None) => now,
            (ms, _) => e.at + ms,
        };
        // The thinking after a step belongs to it, up to a while.
        let after = next.unwrap_or(now).min(until + 2 * MINUTE);
        for (to, weight) in [(until.max(e.at + 1_000), weight), (after, 1)] {
            let (mut at, to) = (e.at.max(span.from), to.min(span.to));
            while at < to {
                let slot = (at - span.from) / span.slot;
                let end = (span.from + (slot + 1) * span.slot).min(to);
                if let Some(slot) = slots.get_mut(slot as usize) {
                    slot[did as usize] += (end - at) * weight;
                }
                at = end;
            }
        }
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let most = slot.iter().enumerate().max_by_key(|(_, n)| **n);
        let Some((did, _)) = most.filter(|(_, n)| **n > 0) else {
            continue;
        };
        let did = [Did::Read, Did::Run, Did::Edit, Did::Wait][did];
        let from = span.place(span.from + i as i64 * span.slot);
        let to = span.place(span.from + (i as i64 + 1) * span.slot).min(1.);
        match pieces.last_mut() {
            Some(last) if last.2 == did && (last.1 - from).abs() < 0.001 => last.1 = to,
            _ => pieces.push((from, to, did)),
        }
    }
    pieces
}

fn did_color(did: Did, p: &Palette) -> Hsla {
    match did {
        Did::Read => p.muted.opacity(0.3),
        Did::Run => p.muted.opacity(0.66),
        Did::Edit => p.info,
        Did::Wait => p.warn,
    }
}

/// The picture beside a finished session, in the units of the window.
const SMALL: (f32, f32) = (190., 120.);

/// Only as many points as the place it is shown in has on a sharp screen.
fn small_picture(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let film = Film::from_bytes(bytes).and_then(|f| f.frames.into_iter().next_back());
    let picture = match &film {
        Some((_, last)) => image::load_from_memory(last),
        None => image::load_from_memory(bytes),
    };
    let picture = picture.ok()?;
    let (w, h) = (picture.width() as f32, picture.height() as f32);
    let fill = (2. * SMALL.0 / w).max(2. * SMALL.1 / h).min(1.);
    let picture = picture.thumbnail_exact((w * fill).ceil() as u32, (h * fill).ceil() as u32);
    Some(crate::player::ready(picture.into_rgba8()))
}

/// Draws itself from left to right while `drawn` goes from 0 to 1. `tip` marks where it is now.
fn draw(pieces: Rc<[Piece]>, tip: Option<Hsla>, p: Palette, drawn: f32) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            together(area, window, |window| {
                let gap = px(1.);
                for (from, to, did) in pieces.iter() {
                    let height = area.size.height * rise(drawn, *from);
                    let (left, right) = (area.size.width * *from, area.size.width * *to);
                    let top = area.top() + (area.size.height - height) / 2.;
                    let place = Bounds::new(
                        point(area.left() + left, top),
                        size((right - left - gap).max(px(1.)), height),
                    );
                    let round = px(1.5).min(height / 2.);
                    window.paint_quad(fill(place, did_color(*did, &p)).corner_radii(round));
                }
                if let (Some(color), Some((_, end, _))) = (tip, pieces.last()) {
                    let side = area.size.height;
                    let at = area.left() + (area.size.width * *end - px(3.)).max(px(0.));
                    let place = Bounds::new(point(at, area.top()), size(px(3.), side));
                    window.paint_quad(fill(place, color.opacity(drawn)).corner_radii(px(1.5)));
                }
            });
        },
    )
}

/// A few threads that are nobody's, to show how a look looks.
pub fn sample(p: &Palette) -> Div {
    use Did::{Edit, Read, Run, Wait};
    let rows: [&[Piece]; 4] = [
        &[
            (0.1, 0.2, Read),
            (0.22, 0.42, Edit),
            (0.44, 0.7, Run),
            (0.72, 1., Edit),
        ],
        &[
            (0., 0.28, Run),
            (0.3, 0.4, Read),
            (0.42, 0.55, Edit),
            (0.57, 1., Wait),
        ],
        &[(0.2, 0.5, Edit), (0.52, 0.62, Read), (0.64, 1., Run)],
        &[
            (0.06, 0.16, Run),
            (0.18, 0.36, Read),
            (0.38, 0.76, Run),
            (0.78, 0.96, Edit),
        ],
    ];
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .children(rows.map(|row| {
            let drawn = draw(row.to_vec().into(), None, *p, 1.);
            div().h(px(5.)).child(drawn.size_full())
        }))
}

impl Alibi {
    /// The clock every session on the page shares.
    fn shared_span(&self, leads: &[&Agent]) -> Span {
        let from = leads.iter().map(|a| a.started_at).min();
        Span::new(from.unwrap_or(self.now), self.now)
    }

    pub fn legend(&self, cx: &App) -> Div {
        let p = palette(cx);
        let part = |did: Did, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(
                    div()
                        .w(px(14.))
                        .h(px(5.))
                        .rounded(px(1.5))
                        .bg(did_color(did, &p)),
                )
                .child(text)
        };
        div()
            .flex()
            .flex_none()
            .gap(px(16.))
            .text_size(px(12.))
            .text_color(p.muted)
            .child(part(Did::Edit, "changing files"))
            .child(part(Did::Run, "reading and running"))
            .child(part(Did::Wait, "waiting for you"))
    }

    /// Everyone in a session, one thread each, the lead first.
    fn weave(&self, lead: &Agent, span: Span, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let crew = self.now_all.crew(lead.id);
        let everyone = [lead.id].into_iter().chain(crew.iter().copied());
        // The work of who finished long ago is not on this stretch.
        let all: Vec<&Agent> = everyone
            .filter_map(|id| self.world.agents.get(&id))
            .filter(|a| a.ended_at.is_none_or(|end| end > span.from))
            .collect();
        let hidden = all.len().saturating_sub(THREADS);
        let alone = all.len() < 2;
        let (pitch, thick) = if alone { (18., 14.) } else { (7.4, 5.4) };
        div()
            .flex()
            .flex_col()
            .children(all.into_iter().take(THREADS).map(|a| {
                let id = a.id;
                let pieces: Rc<[Piece]> = thread(self.world.events(id), span, self.now).into();
                let tip = match a.state {
                    AgentState::Working | AgentState::Starting => Some(p.text),
                    AgentState::Failed => Some(p.bad),
                    _ => None,
                };
                let name: SharedString = format!("{}: {}", a.name, self.doing_now(a)).into();
                div()
                    .id(("thread", id as u64))
                    .named(name.clone(), &p)
                    .flex()
                    .items_center()
                    .h(px(pitch))
                    .rounded(px(2.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.select))
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .child(div().w_full().h(px(thick)).with_animation(
                        ("thread-in", id as u64),
                        draw_strip(),
                        move |d, t| d.child(draw(pieces.clone(), tip, p, t).size_full()),
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_agent(id, window, cx);
                    }))
            }))
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .pt(px(5.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(format!("{hidden} more")),
                )
            })
    }

    /// The sessions that are open: the biggest one across the page, the others side by side.
    pub fn woven(&self, leads: &[&Agent], narrow: bool, cx: &mut Context<Self>) -> Div {
        let span = self.shared_span(leads);
        let mut leads = leads.to_vec();
        leads.reverse();
        let size = |a: &&Agent| self.now_all.crew(a.id).len();
        if let Some(most) = leads.iter().map(size).max()
            && let Some(at) = leads.iter().position(|a| size(a) == most)
        {
            let first = leads.remove(at);
            leads.insert(0, first);
        }
        let mut cards = leads.iter().enumerate();
        let first = cards
            .next()
            .map(|(i, a)| self.session_card(a, span, i, true, cx));
        let rest: Vec<AnyElement> = cards
            .map(|(i, a)| self.session_card(a, span, i, narrow, cx))
            .collect();
        div().children(first).child(
            div()
                .grid()
                .grid_cols(if narrow { 1 } else { 2 })
                .gap_x(px(36.))
                .children(rest),
        )
    }

    fn session_card(
        &self,
        lead: &Agent,
        span: Span,
        index: usize,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let id = lead.id;
        let plan = self.world.plan(id);
        let result = self.world.result(id).filter(|_| !lead.state.is_live());
        let step = self.world.current_step(id).map(|(_, s)| s.text.clone());
        let head = div()
            .id(("work", id as u64))
            .named(format!("{}, open", lead.name), &p)
            .rounded(px(6.))
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(lead.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(5.))
                            .text_color(p.muted)
                            .map(|d| match result.map(|t| self.world.verdict(t)) {
                                Some(v) => {
                                    d.child(div().text_color(p.words(v)).child(verdict_word(v)))
                                }
                                None => d.children(self.progress(id)),
                            })
                            .when(wide && result.is_none(), |d| {
                                d.children(step.clone().map(|text| {
                                    div()
                                        .max_w(px(420.))
                                        .truncate()
                                        .text_color(p.text)
                                        .child(text)
                                }))
                            }),
                    ),
            )
            .when(!plan.is_empty(), |d| {
                d.child(div().pt(px(9.)).child(steps_bar(plan, &p)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(id, cx)));
        let card = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(11.))
            .pt(px(26.))
            .child(head)
            .map(|d| match result {
                Some(task) => d.child(self.finished_card(lead, task, cx)),
                None => d.child(self.weave(lead, span, cx)).child(self.people_line(
                    lead,
                    step.filter(|_| !wide),
                    &p,
                )),
            })
            .children(self.who_asks(lead, cx));
        arrive(card, ("work-in", id as u64), index, point(px(0.), px(12.))).into_any_element()
    }

    /// "Close the weak ones. 13 working, 2 finished"
    fn people_line(&self, lead: &Agent, step: Option<String>, p: &Palette) -> Div {
        let crew = self.now_all.crew(lead.id).iter();
        let states: Vec<AgentState> = crew
            .filter_map(|id| Some(self.world.agents.get(id)?.state))
            .collect();
        let of = |f: fn(AgentState) -> bool| states.iter().filter(|s| f(**s)).count();
        let working = of(|s| matches!(s, AgentState::Working | AgentState::Starting));
        let people: Vec<String> = [(working, "working"), (of(|s| !s.is_live()), "finished")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        let time = lasted(lead.ended_at.unwrap_or(self.now) - lead.started_at);
        let text = match people.is_empty() {
            true => self.doing_now(lead),
            false => people.join(", "),
        };
        div()
            .flex()
            .justify_between()
            .gap(px(12.))
            .text_size(px(12.))
            .text_color(p.muted)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(match step.filter(|_| !people.is_empty()) {
                        Some(step) => format!("{step}. {text}"),
                        None => text,
                    }),
            )
            .child(div().flex_none().child(time))
    }

    /// Who stopped for the user in this session, with the way to answer.
    fn who_asks(&self, lead: &Agent, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let everyone = [lead.id].into_iter();
        let everyone = everyone.chain(self.now_all.crew(lead.id).iter().copied());
        let asking: Vec<Id> = everyone
            .filter(|id| self.now_all.standing(*id) == Standing::Asks)
            .collect();
        let id = *asking.first()?;
        let a = self.world.agents.get(&id)?;
        let more = asking.len() - 1;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(11.))
                .child(icon("question", 16., p.warn))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(a.name.clone()),
                        )
                        .child(div().truncate().child(self.doing_now(a)))
                        .when(more > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(format!("{more} more waiting here")),
                            )
                        }),
                )
                .child(
                    button(("answer", id as u64), "back", "Answer", "", true, &p).on_click(
                        cx.listener(move |this, _, window, cx| this.answer(id, window, cx)),
                    ),
                )
                .into_any_element(),
        )
    }

    /// The newest thing to look at of a finished task, and whether it is a film.
    fn seen(&self, task: &Task) -> Option<&Evidence> {
        let claims = self.world.claims(task.id).iter();
        let all = claims.flat_map(|c| self.world.evidence(c.id));
        let to_see = all.filter(|e| {
            e.blob.is_some() && matches!(e.kind, EvidenceKind::Screenshot | EvidenceKind::Recording)
        });
        to_see.max_by_key(|e| (e.created_at, e.id))
    }

    /// Gets a small picture of each finished session, once. Of a film, the way it ended.
    pub fn fetch_pictures(&mut self, leads: &[Id], window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted = Vec::new();
        for id in leads {
            let Some(task) = self.world.result(*id) else {
                continue;
            };
            let Some(e) = self.seen(task) else { continue };
            let key = e.blob.clone().unwrap_or_default();
            if !self.small.contains_key(&key) {
                let (task, e) = (task.clone(), e.clone());
                self.fetch(&task, Some(&e));
                if let Some(bytes) = self.blobs.get(&key).cloned() {
                    self.small.insert(key.clone(), None);
                    let (key, make) = (key.clone(), async move { small_picture(&bytes) });
                    cx.spawn(async move |this, cx| {
                        let picture = cx.background_executor().spawn(make).await;
                        let _ = this.update(cx, |this, cx| {
                            if let Some(place) = this.small.get_mut(&key) {
                                *place = picture;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
            wanted.push(key);
        }
        for (_, old) in self.small.extract_if(|key, _| !wanted.contains(key)) {
            if let Some(old) = old {
                cx.drop_image(old, Some(window));
            }
        }
    }

    fn finished_card(&self, lead: &Agent, task: &Task, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let id = task.id;
        let key = self.seen(task).and_then(|e| e.blob.as_ref());
        let picture = key.and_then(|key| self.small.get(key)?.clone());
        let report = self.world.report(id);
        let said = report.and_then(|r| r.done.first().cloned());
        let said = said.or_else(|| self.world.claims(id).first().map(|c| c.text.clone()));
        let asked = report.and_then(|r| r.question.as_ref());
        let asked = asked.filter(|q| q.answer.is_none());
        let lead_id = lead.id;
        div()
            .flex()
            .gap(px(16.))
            .children(picture.map(|picture| {
                div()
                    .id(("seen", id as u64))
                    .named("See the evidence", &p)
                    .flex_none()
                    .w(px(SMALL.0))
                    .h(px(SMALL.1))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.line)
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.muted))
                    .child(
                        img(picture)
                            .size_full()
                            .rounded(px(7.))
                            .object_fit(ObjectFit::Cover),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_task(id, cx)))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(said.map(|text| div().line_clamp(2).child(text)))
                    .when_some(asked, |d, q| {
                        d.child(div().text_color(p.warn).line_clamp(2).child(q.text.clone()))
                            .children(q.options.get(q.pick).map(|best| {
                                div()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(format!("Recommended: {}", best.label.to_lowercase()))
                            }))
                    })
                    .child(div().flex().pt(px(2.)).child(match asked.is_some() {
                        true => {
                            button(("decide", id as u64), "back", "Decide", "", true, &p).on_click(
                                cx.listener(move |this, _, _, cx| this.open_work(lead_id, cx)),
                            )
                        }
                        false => {
                            button(("look", id as u64), "seal", "Review it", "", true, &p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_task(id, cx);
                                    this.show(View::Review, cx);
                                }),
                            )
                        }
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The framework has a `test` of its own.
    use core::prelude::v1::test;

    fn event(at: Millis, kind: EventKind, duration_ms: i64) -> Event {
        Event {
            id: at,
            agent_id: 1,
            at,
            kind,
            tool: "".into(),
            summary: "".into(),
            path: None,
            duration_ms,
        }
    }

    #[test]
    fn a_thread_shows_what_was_done_most_and_the_wait_until_now() {
        let now = 100 * MINUTE;
        let span = Span::new(now - 42 * MINUTE, now);
        assert_eq!(span.slot, 35_000);
        let events = [
            event(now - 40 * MINUTE, EventKind::Read, 60_000),
            event(now - 39 * MINUTE, EventKind::Edit, 60_000),
            event(now - 38 * MINUTE, EventKind::Run, 30_000),
            event(now - 5 * MINUTE, EventKind::Waiting, 0),
        ];
        let pieces = thread(&events, span, now);
        let did: Vec<Did> = pieces.iter().map(|p| p.2).collect();
        assert_eq!(did, [Did::Read, Did::Edit, Did::Run, Did::Wait]);
        // Between the command and the wait nothing went on, and the wait reaches the end.
        assert!(pieces[3].0 - pieces[2].1 > 0.5);
        assert_eq!(pieces[3].1, 1.);
        // A second later the cuts are where they were.
        let later = Span::new(now - 42 * MINUTE + 1_000, now + 1_000);
        assert_eq!(later.from, span.from);
    }

    #[test]
    fn thousands_of_steps_become_a_few_pieces() {
        let now = 100 * MINUTE;
        let kinds = [EventKind::Read, EventKind::Edit, EventKind::Run];
        let events: Vec<Event> = (0..50_000)
            .map(|i| event(now - (50_000 - i) * 60, kinds[i as usize % 3], 60))
            .collect();
        assert!(thread(&events, Span::new(0, now), now).len() <= 90);
    }
}
