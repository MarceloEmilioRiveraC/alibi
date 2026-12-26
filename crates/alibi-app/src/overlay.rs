//! What opens over the window: find or run, a new session, settings, and the note sent back
//! to an agent. Also the first screen, when there is nothing yet.

use std::path::PathBuf;

use alibi_core::*;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::live::{Start, folder_name, returned};
use crate::motion::drop_in;
use crate::settings::Closing;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

pub enum Overlay {
    Find {
        query: Entity<InputState>,
        at: usize,
        _heard: Subscription,
    },
    New {
        name: Entity<InputState>,
        folder: Option<PathBuf>,
        model: usize,
        /// Its place in `LEADERS`.
        leader: usize,
        /// What to do, for those without a terminal to say it in.
        task: Entity<TextareaState>,
        _heard: Subscription,
    },
    Settings {
        sure: bool,
    },
    How,
    Yours,
    Others,
    /// The window closes while agents work.
    Leaving,
    Rename {
        session: Id,
        name: Entity<InputState>,
        _heard: Subscription,
    },
}

const MODELS: [(&str, Option<&str>); 4] = [
    ("Your default", None),
    ("Opus", Some("opus")),
    ("Sonnet", Some("sonnet")),
    ("Haiku", Some("haiku")),
];

/// Who can lead a piece of work, and how it goes with each.
const LEADERS: [(&str, &str); 3] = [
    (
        "Claude Code",
        "In its own terminal, with your account. It can send work to Codex and to local models.",
    ),
    (
        "Codex",
        "Without a terminal, with your account. You write to it from its page, and it can send work to others too.",
    ),
    (
        "Local model",
        "Free and private, with Ollama or LM Studio. Small models lead worse than they work: give them short tasks.",
    ),
];

#[derive(Clone)]
enum Run {
    Task(Id),
    Agent(Id),
    Answer(Id),
    View(View),
    New,
    Settings,
    Yours,
    Others,
    How,
    Theme(&'static str),
}

struct Item {
    icon: &'static str,
    label: String,
    detail: String,
    run: Run,
}

impl Alibi {
    pub fn is_writing(&self) -> bool {
        self.note.is_some()
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = None;
        self.note = None;
        self.letter = None;
        self.take_keys(window, cx);
        cx.notify();
    }

    // ---- find or run

    pub fn find_or_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find a task or an agent, or run a command")
        });
        query.update(cx, |q, cx| q.focus(window, cx));
        let heard =
            cx.subscribe_in(
                &query,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(Overlay::Find { at, .. }) = &mut this.overlay {
                            *at = 0;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.run_found(None, window, cx),
                    _ => {}
                },
            );
        self.overlay = Some(Overlay::Find {
            query,
            at: 0,
            _heard: heard,
        });
        cx.notify();
    }

    fn found(&self, query: &str) -> Vec<Item> {
        let item = |icon, label: &str, detail: String, run| Item {
            icon,
            label: label.to_string(),
            detail,
            run,
        };
        let mut items: Vec<Item> = Vec::new();
        for a in self.waiting_for_you() {
            let asked = format!("{}: {}", a.name, self.doing_now(a));
            items.push(item("question", &asked, "Answer".into(), Run::Answer(a.id)));
        }
        for (t, v) in self.world.review_queue() {
            items.push(item(
                verdict_name(v),
                &t.title,
                verdict_word(v).into(),
                Run::Task(t.id),
            ));
        }
        items.push(item("plus", "New session", "Ctrl N".into(), Run::New));
        for (view, key) in View::ALL
            .into_iter()
            .zip(["Ctrl 1", "Ctrl 2", "Ctrl 3", "Ctrl 4"])
        {
            items.push(item(
                "open",
                &format!("Go to {}", view.label()),
                key.into(),
                Run::View(view),
            ));
        }
        items.push(item("gear", "Settings", "Ctrl ,".into(), Run::Settings));
        items.push(item("image", "Make it yours", String::new(), Run::Yours));
        items.push(item(
            "open",
            "Let other agents in",
            String::new(),
            Run::Others,
        ));
        items.push(item("question", "How it works", String::new(), Run::How));
        for name in names() {
            items.push(item(
                "gear",
                &format!("Look: {name}"),
                String::new(),
                Run::Theme(name),
            ));
        }
        for a in self.world.agents.values().rev() {
            items.push(item(
                "terminal",
                &a.name,
                state_word(a.state).into(),
                Run::Agent(a.id),
            ));
        }
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(Into::into)
            .collect();
        items.retain(|i| {
            let text = format!("{} {}", i.label, i.detail).to_lowercase();
            words.iter().all(|w| text.contains(w))
        });
        items.truncate(60);
        items
    }

    pub fn step_found(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some(Overlay::Find { query, .. }) = &self.overlay else {
            return false;
        };
        let total = self.found(&query.read(cx).value()).len();
        if let Some(Overlay::Find { at, .. }) = &mut self.overlay {
            *at = (*at as isize + by).clamp(0, total.saturating_sub(1) as isize) as usize;
        }
        cx.notify();
        true
    }

    fn run_found(&mut self, pick: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Find { query, at, .. }) = &self.overlay else {
            return;
        };
        let mut items = self.found(&query.read(cx).value());
        let index = pick.unwrap_or(*at);
        if index >= items.len() {
            return;
        }
        let run = items.swap_remove(index).run;
        self.close_overlay(window, cx);
        match run {
            Run::Task(id) => self.open_task(id, cx),
            Run::Agent(id) => self.open_session_of(id, window, cx),
            Run::Answer(id) => self.answer(id, window, cx),
            Run::View(view) => self.open_tab(view, cx),
            Run::New => self.new_session(window, cx),
            Run::Settings => self.open_settings(cx),
            Run::Yours => self.open_yours(cx),
            Run::Others => self.open_others(cx),
            Run::How => self.open_how(cx),
            Run::Theme(name) => self.set_theme(name, cx),
        }
    }

    // ---- new session

    pub fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_demo() {
            self.problem = Some(
                "This is the demo. Start Alibi without --demo to open your own projects.".into(),
            );
            cx.notify();
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("What is it for? Optional"));
        name.update(cx, |n, cx| n.focus(window, cx));
        let heard = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.start_new(window, cx);
            }
        });
        let folder = self.settings.recent.first().cloned();
        self.overlay = Some(Overlay::New {
            name,
            folder,
            model: 0,
            leader: 0,
            task: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .placeholder("What has to be true when it is done?")
            }),
            _heard: heard,
        });
        cx.notify();
    }

    pub fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        };
        let paths = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !matches!(this.overlay, Some(Overlay::New { .. })) {
                    this.new_session(window, cx);
                }
                if let Some(Overlay::New { folder, .. }) = &mut this.overlay {
                    *folder = paths.into_iter().next();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::New {
            name,
            folder,
            model,
            leader,
            task,
            ..
        }) = &self.overlay
        else {
            return;
        };
        let Some(folder) = folder.clone() else {
            return self.choose_folder(window, cx);
        };
        if *leader > 0 {
            let task = task.read(cx).value().trim().to_string();
            if task.is_empty() {
                return;
            }
            let (name, local) = (name.read(cx).value().trim().to_string(), *leader == 2);
            self.settings.used(&folder);
            self.settings.save(&self.data);
            self.start_lead(folder, name, task, local, None);
            return self.close_overlay(window, cx);
        }
        let start = Start {
            folder,
            name: name.read(cx).value().to_string(),
            model: MODELS[*model].1.map(Into::into),
            prompt: None,
            again: None,
        };
        self.start_session(start, window, cx);
    }

    // ---- send back

    pub fn write_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)) else {
            return;
        };
        // Proven work goes back because of something only the user knows.
        let text = match self.world.verdict(task) {
            Verdict::Proven => String::new(),
            _ => returned(&self.world, task),
        };
        self.write_note(text, false, window, cx);
    }

    /// The answer to what the agent asked, in the user's own words.
    pub fn write_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write_note(String::new(), true, window, cx);
    }

    fn write_note(
        &mut self,
        text: String,
        answers: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_answers = answers;
        let note = cx.new(|cx| TextareaState::new(window, cx).rows(7).default_value(text));
        note.update(cx, |n, cx| n.focus(window, cx));
        cx.subscribe_in(&note, window, |this, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            ) {
                this.send_back(window, cx);
            }
        })
        .detach();
        self.note = Some(note);
        cx.notify();
    }

    fn send_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(note), Some(id)) = (self.note.clone(), self.task) else {
            return;
        };
        let text = note.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.note = None;
        if self.note_answers {
            self.reply(id, text, window, cx);
            return self.take_keys(window, cx);
        }
        let Some(agent) = self.world.tasks.get(&id).map(|t| t.agent_id) else {
            return;
        };
        self.problem = None;
        let told = self.is_demo() || self.tell(agent, text.clone(), cx);
        // It is with the agent again, so it leaves the queue until it comes back.
        if told {
            self.accept(cx);
        } else if self.problem.is_none() {
            let lead = self.lead_of(agent);
            self.resume(lead, Some(text), window, cx);
            if self.problem.is_none() {
                self.mark_reviewed(id);
                self.task = None;
                self.claim = 0;
            }
        }
        self.take_keys(window, cx);
        cx.notify();
    }

    pub fn composer(&self, answerable: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(10.))
            .px(px(28.))
            .py(px(14.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(match self.note_answers {
                        true => "Your answer",
                        false => "What the agent will read",
                    }),
            )
            .children(self.note.as_ref().map(Textarea::new))
            .when(!answerable, |d| {
                d.child(
                    div()
                        .text_color(p.muted)
                        .child("Its session is closed. Sending this opens it again."),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button(
                            "send",
                            "back",
                            if self.note_answers {
                                "Answer"
                            } else {
                                "Send back"
                            },
                            "Ctrl Enter",
                            true,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.send_back(window, cx))),
                    )
                    .child(
                        button("cancel", "close", "Cancel", "Esc", false, &p).on_click(
                            cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                        ),
                    ),
            )
    }

    // ---- closing with agents at work

    fn draw_leaving(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let standings = &self.now_all.standings;
        let working = standings.values().filter(|s| **s == Standing::Working);
        let title = match working.count() {
            0 => "Your sessions are still open".to_string(),
            1 => "1 agent is working".to_string(),
            n => format!("{n} agents are working"),
        };
        let way = |id: &'static str, image, label, to: Closing, first: bool| {
            button(id, image, label, "", first, &p).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.close_overlay(window, cx);
                    if to == Closing::Stay {
                        return this.hide(window);
                    }
                    this.calls.leaving = true;
                    cx.quit();
                },
            ))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(24.))
            .child(Self::sheet_title(&title))
            .child(div().text_color(p.muted).child(
                "Without the window they go on, and the icon beside the clock brings it back. \
                 Stopped, each one waits where it was until you continue it.",
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .pt(px(12.))
                    .when(self.calls.tray.is_some(), |d| {
                        d.child(way("stay", "play", "Let them go on", Closing::Stay, true))
                    })
                    .child(way(
                        "leave",
                        "failed",
                        "Stop them and close",
                        Closing::Leave,
                        false,
                    ))
                    .child(
                        button("cancel", "close", "Cancel", "Esc", false, &p).on_click(
                            cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                        ),
                    ),
            )
    }

    // ---- settings

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.overlay = Some(Overlay::Settings { sure: false });
        cx.notify();
    }

    pub fn open_how(&mut self, cx: &mut Context<Self>) {
        self.overlay = Some(Overlay::How);
        cx.notify();
    }

    pub fn set_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        apply(name, &self.settings.colours, cx);
        self.change(|s| s.theme = name.into(), cx);
    }

    pub fn change(
        &mut self,
        how: impl FnOnce(&mut crate::settings::Settings),
        cx: &mut Context<Self>,
    ) {
        how(&mut self.settings);
        if !self.is_demo() {
            self.settings.save(&self.data);
        }
        cx.notify();
    }

    fn text_size(&mut self, by: f32, cx: &mut Context<Self>) {
        let size = (self.settings.terminal_text + by).clamp(10., 24.);
        for live in self.live.values() {
            live.terminal.update(cx, |t, cx| t.set_font_size(size, cx));
        }
        self.change(|s| s.terminal_text = size, cx);
    }

    // ---- drawing

    pub fn overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let overlay = self.overlay.as_ref()?;
        let (width, content) = match overlay {
            Overlay::Find { query, at, .. } => {
                (620., self.draw_find(query, *at, cx).into_any_element())
            }
            Overlay::New {
                name,
                folder,
                model,
                leader,
                task,
                ..
            } => (
                540.,
                self.draw_new(name, folder.as_ref(), *model, (*leader, task), cx)
                    .into_any_element(),
            ),
            Overlay::Settings { sure } => (540., self.draw_settings(*sure, cx).into_any_element()),
            Overlay::How => (640., self.draw_how(cx).into_any_element()),
            Overlay::Yours => (800., self.draw_yours(cx).into_any_element()),
            Overlay::Others => (780., self.draw_others(cx).into_any_element()),
            Overlay::Leaving => (460., self.draw_leaving(cx).into_any_element()),
            Overlay::Rename { name, .. } => (420., self.draw_rename(name, cx).into_any_element()),
        };
        Some(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .items_center()
                // The longest one needs the room.
                .pt(px(if matches!(overlay, Overlay::Settings { .. }) {
                    48.
                } else {
                    96.
                }))
                .bg(black().opacity(if p.dark { 0.5 } else { 0.22 }))
                .on_click(cx.listener(|this, _, window, cx| this.close_overlay(window, cx)))
                .child(drop_in(
                    div()
                        .id("sheet")
                        .role(Role::Dialog)
                        .occlude()
                        .flex()
                        .flex_col()
                        .w(px(width))
                        .max_h(relative(0.92))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.ground)
                        .shadow_lg()
                        .overflow_hidden()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(content),
                    "sheet-in",
                ))
                .into_any_element(),
        )
    }

    fn draw_find(
        &self,
        query: &Entity<InputState>,
        at: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let items = self.found(&query.read(cx).value());
        let first = at.saturating_sub(8);
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(icon("search", 16., p.muted))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .child(Input::new(query).appearance(false)),
                    ),
            )
            .child(
                div()
                    .p(px(6.))
                    .when(items.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(12.))
                                .text_color(p.muted)
                                .child("Nothing matches. Try fewer words."),
                        )
                    })
                    .children(items.into_iter().enumerate().skip(first).take(10).map(
                        |(i, item)| {
                            div()
                                .id(("found", i))
                                .named(item.label.clone(), &p)
                                .tab_stop(false)
                                .aria_selected(i == at)
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .h(px(38.))
                                .px(px(10.))
                                .rounded(px(7.))
                                .cursor_pointer()
                                .when(i == at, |d| d.bg(p.select))
                                .when(i != at, |d| d.hover(|s| s.bg(p.hover)))
                                .child(icon(
                                    item.icon,
                                    14.,
                                    match item.icon {
                                        "proven" => p.good,
                                        "outdated" | "unproven" => p.warn,
                                        "failed" => p.bad,
                                        _ => p.muted,
                                    },
                                ))
                                .child(div().flex_1().min_w_0().truncate().child(item.label))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .child(item.detail),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_found(Some(i), window, cx)
                                }))
                        },
                    )),
            )
    }

    pub fn sheet_title(text: &str) -> Div {
        div()
            .font_family(DISPLAY)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(20.))
            .child(text.to_string())
    }

    pub fn chip(id: impl Into<ElementId>, label: &str, on: bool, p: &Palette) -> Stateful<Div> {
        let (hover, select, muted) = (p.hover, p.select, p.muted);
        div()
            .id(id)
            .named(label.to_string(), p)
            .aria_selected(on)
            .px(px(12.))
            .py(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(if on { p.text } else { p.line })
            .cursor_pointer()
            .when(on, |d| d.bg(select))
            .when(!on, |d| d.text_color(muted).hover(move |s| s.bg(hover)))
            .child(label.to_string())
    }

    fn draw_new(
        &self,
        name: &Entity<InputState>,
        folder: Option<&PathBuf>,
        model: usize,
        (leader, task): (usize, &Entity<TextareaState>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let label = |text: &str| {
            div()
                .mt(px(18.))
                .mb(px(7.))
                .text_size(px(12.))
                .text_color(p.muted)
                .child(text.to_string())
        };
        let ready = folder.is_some();
        div()
            .p(px(24.))
            .child(Self::sheet_title("New session"))
            .child(
                div()
                    .mt(px(4.))
                    .text_color(p.muted)
                    .child("One agent leads and answers to you. The others work for it."),
            )
            .child(label("Who leads"))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .children(LEADERS.iter().enumerate().map(|(i, (name, _))| {
                        Self::chip(("leader", i), name, i == leader, &p).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if let Some(Overlay::New { leader, .. }) = &mut this.overlay {
                                    *leader = i;
                                }
                                cx.notify();
                            },
                        ))
                    })),
            )
            .child(
                div()
                    .mt(px(7.))
                    .text_color(p.muted)
                    .child(LEADERS[leader].1),
            )
            .child(label("Folder"))
            .children(
                self.settings
                    .recent
                    .iter()
                    .chain(folder.filter(|f| !self.settings.recent.contains(f)))
                    .take(5)
                    .enumerate()
                    .map(|(i, f)| {
                        let on = folder == Some(f);
                        let f = f.clone();
                        div()
                            .id(("folder", i))
                            .named(folder_name(&f), &p)
                            .aria_selected(on)
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .h(px(34.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .when(on, |d| d.bg(p.select))
                            .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(folder_name(&f)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(f.display().to_string()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Overlay::New { folder, .. }) = &mut this.overlay {
                                    *folder = Some(f.clone());
                                }
                                cx.notify();
                            }))
                    }),
            )
            .child(
                div().flex().mt(px(6.)).child(
                    button(
                        "choose",
                        "plus",
                        if ready {
                            "Another folder"
                        } else {
                            "Choose a folder"
                        },
                        "",
                        !ready,
                        &p,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
                ),
            )
            .child(label("Name"))
            .child(Input::new(name))
            .when(leader > 0, |d| {
                d.child(label("What should it do?"))
                    .child(Textarea::new(task))
            })
            .when(leader == 0, |d| {
                d.child(label("Model"))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .children(MODELS.iter().enumerate().map(|(i, (label, _))| {
                                Self::chip(("model", i), label, i == model, &p).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(Overlay::New { model, .. }) = &mut this.overlay
                                        {
                                            *model = i;
                                        }
                                        cx.notify();
                                    }),
                                )
                            })),
                    )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(24.))
                    .child(button("no", "close", "Cancel", "Esc", false, &p).on_click(
                        cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                    ))
                    .when(ready, |d| {
                        d.child(
                            button("start", "terminal", "Start session", "Enter", true, &p)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.start_new(window, cx)),
                                ),
                        )
                    }),
            )
    }

    fn draw_settings(&self, sure: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let s = &self.settings;
        let row = |title: &str, help: &str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(20.))
                .py(px(10.))
                .border_t_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(help.to_string()),
                        ),
                )
                .child(div().flex_none().child(control))
        };
        let days = [7, 30, 90, 365];
        div().size_full().child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .p(px(24.))
                .child(Self::sheet_title("Settings").mb(px(14.)))
                .child(
                    row(
                        "Make it yours",
                        "Looks, colours, size, and what is behind the window",
                        button("yours", "image", "Open", "", false, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.open_yours(cx)))
                            .into_any_element(),
                    )
                    .border_t_0(),
                )
                .child(row(
                    "Other agents",
                    "What a session of another app can see and do here",
                    button("others", "open", "Open", "", false, &p)
                        .on_click(cx.listener(|this, _, _, cx| this.open_others(cx)))
                        .into_any_element(),
                ))
                .child(row(
                    "Terminal text",
                    &format!("{} points", s.terminal_text),
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            Self::chip("smaller", "Smaller", false, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.text_size(-1., cx))),
                        )
                        .child(
                            Self::chip("larger", "Larger", false, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.text_size(1., cx))),
                        )
                        .into_any_element(),
                ))
                .child(row(
                    "Ask for proof before finishing",
                    "An agent that changed files without checking them is sent back, twice at most",
                    switch(
                        "proof",
                        "Ask for proof before finishing",
                        s.require_proof,
                        &p,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.change(|s| s.require_proof ^= true, cx)),
                    )
                    .into_any_element(),
                ))
                .child(row(
                    "Show me the result",
                    "Agents end with a short report, and a recording if a page changed",
                    switch("report", "Show me the result", s.ask_report, &p)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.change(|s| s.ask_report ^= true, cx)),
                        )
                        .into_any_element(),
                ))
                .child(row(
                    "Call me",
                    "Flashes the taskbar when an agent asks or finishes",
                    switch("call", "Call me", s.call_me, &p)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.change(|s| s.call_me ^= true, cx)),
                        )
                        .into_any_element(),
                ))
                .child(row(
                    "Local workers at once",
                    "The others wait in line. One model fills most computers",
                    div()
                        .flex()
                        .gap(px(6.))
                        .children([1, 2, 4].map(|n| {
                            let on = s.local_workers == n;
                            Self::chip(("local", n as usize), &n.to_string(), on, &p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.change(|s| s.local_workers = n, cx)
                                }),
                            )
                        }))
                        .into_any_element(),
                ))
                .child(row(
                    "Keep finished work",
                    "Then it is forgotten",
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(days.map(|d| {
                            let label = if d == 365 {
                                "1 year".to_string()
                            } else {
                                format!("{d} days")
                            };
                            Self::chip(("days", d as usize), &label, s.keep_days == d, &p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.change(|s| s.keep_days = d, cx)
                                }),
                            )
                        }))
                        .into_any_element(),
                ))
                .child(row(
                    "Everything stays on this computer",
                    &self.data.display().to_string(),
                    button(
                        "forget",
                        "failed",
                        if sure {
                            "Yes, forget it all"
                        } else {
                            "Forget everything"
                        },
                        "",
                        sure,
                        &p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        match &mut this.overlay {
                            Some(Overlay::Settings { sure }) if !*sure => *sure = true,
                            _ => {
                                if let Some(recorder) = &this.recorder {
                                    recorder.wipe();
                                }
                                this.overlay = None;
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                ))
                .overflow_y_scrollbar(),
        )
    }

    /// Something went wrong or cannot be done, said once and out of the way.
    pub fn problem_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let text = self.problem.clone()?;
        Some(
            div()
                .absolute()
                .top(px(52.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("problem")
                        .named(format!("{text}. Close"), &p)
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .max_w(px(620.))
                        .px(px(16.))
                        .py(px(11.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.select)
                        .shadow_lg()
                        .cursor_pointer()
                        .child(div().min_w_0().child(text))
                        .child(icon("close", 14., p.muted))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.problem = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The first screen: one thing to do, and what will happen.
    pub fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        if !self.ready && !self.is_demo() {
            let text = div().text_color(p.muted).child("Opening your history");
            return div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(text);
        }
        let point = |name: &str, title: &str, text: &str| {
            div()
                .flex()
                .gap(px(14.))
                .child(div().pt(px(2.)).child(icon(name, 17., p.muted)))
                .child(
                    div()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(title.to_string()),
                        )
                        .child(div().text_color(p.muted).child(text.to_string())),
                )
        };
        div().flex().size_full().items_center().justify_center().child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .w(px(460.))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::SEMIBOLD).text_size(px(30.)).line_height(relative(1.15)).child("Your agents say it works.").child(div().child("See the proof.")))
                .child(point("terminal", "Work as you always do", "Open Claude Code here. It is the same program, with your account and settings."))
                .child(point("proven", "Every claim gets checked", "Tests, builds and changes are recorded as they happen. If the code changes later, the proof expires."))
                .child(point("server", "Nothing leaves this computer", "No account, no cloud. You can delete the history whenever you want."))
                .child(div().flex().mt(px(8.)).child(
                    button("first", "plus", "Open a project", "Ctrl N", true, &p).h(px(40.)).on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
                ).child(
                    button("how", "question", "How it works", "", false, &p).h(px(40.)).on_click(cx.listener(|this, _, _, cx| this.open_how(cx))),
                ).gap(px(8.))),
        )
    }
}
