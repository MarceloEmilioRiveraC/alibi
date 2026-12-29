//! Answering an agent without its terminal: a permission, a question or a plan.

use std::collections::BTreeSet;

use alibi_agents::{Choice, Reply, Request, Wants};
use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::menu::Undo;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

/// A yes this soon after something new came in was meant for what was there before.
const TOO_SOON: Millis = 700;
/// What fits in a row whole. Nobody says yes to what they cannot see.
const FITS: usize = 180;

/// What was picked so far, by question.
pub type Picked = Vec<BTreeSet<usize>>;

fn fits(what: &str) -> bool {
    what.chars().count() <= FITS && what.lines().count() <= 3
}

/// Whether a question can be read whole in its row, with what each answer means.
fn is_short(one: &Choice) -> bool {
    let option = |(label, means): &(String, String)| label.len() <= 60 && fits(means);
    fits(&one.question) && one.options.len() <= 4 && one.options.iter().all(option)
}

/// The demo has no agents behind it, but it should look like the real thing.
fn made_up(agent: &Agent, question: &str) -> Request {
    let (tool, input) = match question.strip_prefix("Run: ") {
        Some(command) => (
            "Bash",
            serde_json::json!({ "command": command.trim_end_matches('?') }),
        ),
        None if question.starts_with("Two coupons") => (
            "AskUserQuestion",
            serde_json::json!({ "questions": [{ "question": question, "options": [
                { "label": "Add them up", "description": "Two of 10 % take 20 % off" },
                { "label": "Keep the larger", "description": "The other one is not used" },
            ] }] }),
        ),
        None => (
            "Bash",
            serde_json::json!({ "command": "git rm public/old/*.png",
                                "description": "Delete 14 images that no page uses" }),
        ),
    };
    let held = agent.id as u64;
    Request::new(held, agent.id, question.into(), tool, input)
}

impl Alibi {
    /// What an agent waits for, if it can be answered here.
    pub fn ask_of(&self, agent: Id) -> Option<Request> {
        if self.is_demo() {
            let a = self.world.agents.get(&agent)?;
            return Some(made_up(a, self.world.question(agent)?));
        }
        let live = self.live.get(&self.session_of(agent)?)?;
        let mut asks = live.translator.asks().iter();
        asks.find(|r| r.agent_id == agent).cloned()
    }

    /// Before they are drawn: one that came or went moves the others under the pointer.
    pub fn note_asks(&mut self) {
        let asks = self.live.values().flat_map(|l| l.translator.asks());
        let mut drawn: Vec<u64> = asks.map(|a| a.held).collect();
        // The rows without buttons for a permission move the others too.
        let rows = self.world.needs_you();
        drawn.extend(rows.iter().map(|a| a.id as u64 | 1 << 63));
        drawn.sort_unstable();
        if drawn != self.asks_drawn.0 {
            self.asks_drawn = (drawn, now());
        }
    }

    fn just_moved(&self) -> bool {
        now() - self.asks_drawn.1.max(self.replied_at) < TOO_SOON
    }

    /// Tells the agent what the user pressed. Nothing else calls this: no other program can.
    fn reply_to(
        &mut self,
        ask: &Request,
        reply: Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let gives = matches!(reply, Reply::Allow | Reply::Answers(_));
        if gives && self.just_moved() {
            self.problem =
                Some("The requests changed just then. Look at it and press again.".into());
            return;
        }
        self.problem = None;
        self.replied_at = now();
        self.picked.remove(&ask.held);
        let said = match (&reply, &ask.wants) {
            (Reply::Allow, Wants::Plan(_)) => "You approved the plan",
            (Reply::Allow, _) => "You allowed it, this time only",
            (Reply::Answers(_), _) => "It has your answer",
            (Reply::Deny, _) => "You said no, and it knows",
            (Reply::Terminal, _) => "",
        };
        if self.is_demo() {
            if reply == Reply::Terminal {
                self.problem =
                    Some("This is the demo: there is no terminal behind this question.".into());
                return;
            }
            self.record(vec![Change::AgentState {
                agent_id: ask.agent_id,
                state: AgentState::Working,
                at: now(),
            }]);
            return self.did(Undo::Said(said.into()));
        }
        let live = self
            .session_of(ask.agent_id)
            .and_then(|id| self.live.get_mut(&id));
        let (Some(live), Some(words)) = (live, ask.said(&reply)) else {
            self.problem = Some("That answer does not fit. Answer in its terminal.".into());
            return;
        };
        let went = live.receiver.answer(ask.held, &words);
        let in_terminal = reply == Reply::Terminal;
        let news = live.translator.replied(ask.held, in_terminal || !went);
        self.record(news.changes);
        if in_terminal {
            self.open_session_of(ask.agent_id, window, cx);
        } else if went {
            self.did(Undo::Said(said.into()));
        } else {
            self.problem =
                Some("It was not waiting for this any more. Look in its terminal.".into());
        }
    }

    fn reply_button(
        &self,
        ask: &Request,
        reply: Reply,
        label: &str,
        icon: &str,
        main: bool,
        cx: &mut Context<Self>,
    ) -> crate::motion::Key {
        let p = palette(cx);
        let id = SharedString::from(format!("reply {} {label}", ask.held));
        let ask = ask.clone();
        button(id, icon, label, "", main, &p).on_click(
            cx.listener(move |this, _, window, cx| this.reply_to(&ask, reply.clone(), window, cx)),
        )
    }

    /// Yes and no beside a request that fits in its row. `None` if it has to be opened to be read.
    pub fn quick_reply(&self, ask: &Request, main: bool, cx: &mut Context<Self>) -> Option<Div> {
        let row = div().flex().flex_wrap().gap(px(8.));
        match &ask.wants {
            Wants::Tool { what, .. } if fits(what) => Some(
                row.child(self.reply_button(ask, Reply::Allow, "Allow once", "proven", main, cx))
                    .child(self.reply_button(ask, Reply::Deny, "Deny", "close", false, cx)),
            ),
            Wants::Answers(all) if all.len() == 1 && !all[0].many && is_short(&all[0]) => {
                let options = all[0].options.iter().map(|(label, _)| {
                    let reply = Reply::Answers(vec![vec![label.clone()]]);
                    self.reply_button(ask, reply, label, "right", false, cx)
                });
                Some(row.children(options.collect::<Vec<_>>()))
            }
            _ => None,
        }
    }

    /// The whole of what it would do, under the name of the tool.
    pub fn asked_whole(&self, ask: &Request, p: &Palette) -> Option<Div> {
        let what = match &ask.wants {
            Wants::Tool { what, .. } => what,
            Wants::Answers(all) if all.len() == 1 && !all[0].many && is_short(&all[0]) => {
                let means = all[0].options.iter().filter(|(_, means)| !means.is_empty());
                let means = means.map(|(label, means)| {
                    let small = div().text_size(px(12.)).text_color(p.muted);
                    small.child(format!("{label}: {means}"))
                });
                return Some(div().mt(px(2.)).children(means));
            }
            _ => return None,
        };
        fits(what).then(|| {
            div()
                .mt(px(2.))
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(p.muted)
                .child(what.clone())
        })
    }

    /// Everything it asks, in the page about the agent.
    pub fn ask_box(&self, ask: &Request, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let title = match &ask.wants {
            Wants::Tool { tool, .. } => format!("It wants to use {tool}"),
            Wants::Answers(_) => "It asks you".into(),
            Wants::Plan(_) => "It has a plan and waits for your yes".into(),
        };
        let whole = |id: &'static str, text: &str| {
            div()
                .id(id)
                .mt(px(8.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p(px(10.))
                .rounded(px(6.))
                .bg(p.ground)
                .text_size(px(12.5))
                .child(div().w_full().child(text.to_string()))
        };
        let body = match &ask.wants {
            Wants::Tool { what, .. } => whole("asked", what).font_family(MONO).into_any_element(),
            Wants::Plan(plan) => whole("asked", plan).into_any_element(),
            Wants::Answers(_) => self.questions(ask, cx).into_any_element(),
        };
        let buttons = match &ask.wants {
            Wants::Answers(all) => {
                let picked = self.picked.get(&ask.held);
                let ready = picked.is_some_and(|picked| picked.iter().all(|one| !one.is_empty()));
                let reply = picked.filter(|_| ready).map(|picked| {
                    let labels = all.iter().zip(picked).map(|(q, one)| {
                        let label = |i: &usize| q.options.get(*i).map(|o| o.0.clone());
                        one.iter().filter_map(label).collect()
                    });
                    Reply::Answers(labels.collect())
                });
                let send =
                    reply.map(|r| self.reply_button(ask, r, "Send the answer", "back", true, cx));
                vec![
                    send,
                    Some(self.reply_button(ask, Reply::Deny, "Do not answer", "close", false, cx)),
                ]
            }
            Wants::Plan(_) => vec![
                Some(self.reply_button(ask, Reply::Allow, "Approve the plan", "proven", true, cx)),
                Some(self.reply_button(ask, Reply::Deny, "Not like this", "close", false, cx)),
            ],
            Wants::Tool { .. } => vec![
                Some(self.reply_button(ask, Reply::Allow, "Allow once", "proven", true, cx)),
                Some(self.reply_button(ask, Reply::Deny, "Deny", "close", false, cx)),
            ],
        };
        // The key that goes through everyone lands here, where Enter gives nothing away.
        let terminal = self
            .reply_button(
                ask,
                Reply::Terminal,
                "Answer in the terminal",
                "terminal",
                false,
                cx,
            )
            .track_focus(&self.to_answer);
        div()
            .mt(px(16.))
            .p(px(14.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.line)
            .bg(p.hover.opacity(0.5))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.warn)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Waiting for you"),
            )
            .child(div().mt(px(4.)).text_size(px(14.)).child(title))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .mt(px(12.))
                    .children(buttons.into_iter().flatten())
                    .child(terminal),
            )
    }

    fn questions(&self, ask: &Request, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Wants::Answers(all) = &ask.wants else {
            return div();
        };
        let (held, total) = (ask.held, all.len());
        let mut rows = Vec::new();
        for (q, one) in all.iter().enumerate() {
            rows.push(
                div()
                    .mt(px(if q > 0 { 14. } else { 8. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(one.question.clone())
                    .into_any_element(),
            );
            if one.many {
                let more = div().text_size(px(12.)).text_color(p.muted);
                rows.push(more.child("More than one can be chosen").into_any_element());
            }
            for (i, (label, means)) in one.options.iter().enumerate() {
                let picked = self.picked.get(&held);
                let on = picked.is_some_and(|all| all.get(q).is_some_and(|one| one.contains(&i)));
                let many = one.many;
                let name = match on {
                    true => format!("{label}, chosen"),
                    false => label.clone(),
                };
                rows.push(
                    div()
                        .id(SharedString::from(format!("option {held} {q} {i}")))
                        .named(name, &p)
                        .flex()
                        .items_start()
                        .gap(px(9.))
                        .mt(px(6.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(if on { p.text } else { p.line })
                        .cursor_pointer()
                        .hover(|s| s.bg(p.select))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let empty = || vec![BTreeSet::new(); total];
                            let all = this.picked.entry(held).or_insert_with(empty);
                            let had = all[q].contains(&i);
                            if !many {
                                all[q].clear();
                            }
                            match had {
                                true => _ = all[q].remove(&i),
                                false => _ = all[q].insert(i),
                            }
                            cx.notify();
                        }))
                        .child(div().mt(px(2.)).child(icon(
                            if on { "proven" } else { "ring" },
                            14.,
                            if on { p.text } else { p.muted },
                        )))
                        .child(div().flex_1().min_w_0().child(label.clone()).when(
                            !means.is_empty(),
                            |d| {
                                let small = div().text_size(px(12.)).text_color(p.muted);
                                d.child(small.child(means.clone()))
                            },
                        ))
                        .into_any_element(),
                );
            }
        }
        div().children(rows)
    }
}
