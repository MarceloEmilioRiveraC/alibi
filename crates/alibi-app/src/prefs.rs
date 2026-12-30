//! The settings, in one sheet with a page for each part.

use alibi_agents::programs::{self, Choices};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::keys::{self, SHORTCUTS};
use crate::overlay::Overlay;
use crate::settings::Closing;
use crate::theme::px;
use crate::theme::*;
use crate::tray::with_windows;
use crate::ui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Looks,
    Agents,
    Blocks,
    Scheduled,
    Notices,
    Window,
    Keys,
    Others,
    Storage,
}

impl Page {
    const ALL: [Self; 9] = [
        Self::Looks,
        Self::Agents,
        Self::Blocks,
        Self::Scheduled,
        Self::Notices,
        Self::Window,
        Self::Keys,
        Self::Others,
        Self::Storage,
    ];

    /// Other names for what is in it, so that Find knows them.
    pub fn words(self) -> &'static str {
        match self {
            Page::Looks => {
                "theme themes dark light colour color text size font zoom density compact spacing motion animation wallpaper background picture"
            }
            Page::Agents => {
                "default model effort instructions prompt worktree copy branch proof report workers"
            }
            Page::Blocks => "block forbid rule rules guard mistakes week lint review stop",
            Page::Scheduled => "schedule scheduled task tasks cron timer routine every day week",
            Page::Notices => "notification notifications alert alerts sound mute bell",
            Page::Window => "tray startup autostart boot close quit sidebar terminal font editor",
            Page::Keys => "keyboard hotkey hotkeys keys bindings",
            Page::Others => "mcp server program programs connect permission level",
            Page::Storage => "storage data delete forget clear privacy days disk space",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Looks => "Looks",
            Self::Agents => "Sessions",
            Self::Blocks => "Blocks",
            Self::Scheduled => "Scheduled",
            Self::Notices => "Notices",
            Self::Window => "Window",
            Self::Keys => "Shortcuts",
            Self::Others => "Other agents",
            Self::Storage => "History",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Looks => "image",
            Self::Agents => "terminal",
            Self::Blocks => "block",
            Self::Scheduled => "again",
            Self::Notices => "bell",
            Self::Window => "window",
            Self::Keys => "keys",
            Self::Others => "open",
            Self::Storage => "outdated",
        }
    }

    /// As it is written after `--sheet`.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "settings" | "yours" => Self::Looks,
            "agents" => Self::Agents,
            "blocks" => Self::Blocks,
            "scheduled" => Self::Scheduled,
            "notices" => Self::Notices,
            "window" => Self::Window,
            "keys" => Self::Keys,
            "others" => Self::Others,
            "storage" => Self::Storage,
            _ => return None,
        })
    }
}

/// The settings while they are open.
pub struct Prefs {
    pub page: Page,
    /// Asked once whether to forget everything.
    sure: bool,
    /// Whether Alibi starts with Windows. Read when the sheet opens, not on every frame.
    with_windows: bool,
    /// The editors this computer has. Looked for once too.
    editors: Vec<(&'static str, &'static str)>,
    words: Entity<TextareaState>,
    pub block: crate::lessons::NewBlock,
    /// The shortcut that waits for its new keys, and what was wrong with the last ones.
    choosing: Option<(&'static str, Option<String>)>,
    _heard: [Subscription; 2],
}

impl Alibi {
    pub fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::Settings(prefs)) = &mut self.overlay {
            prefs.page = page;
            return cx.notify();
        }
        self.look_for_programs();
        let words = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("Answer in Spanish. Never touch the database without asking.")
                .default_value(self.settings.instructions.clone())
        });
        let heard = cx.subscribe(&words, |this, words, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.settings.instructions = words.read(cx).value().to_string();
            } else if matches!(event, InputEvent::Blur) {
                this.change(|_| {}, cx);
            }
        });
        // Before any shortcut gets it, because it may be the one of something else.
        let me = cx.weak_entity();
        let pressed = cx.intercept_keystrokes(move |event, _, cx| {
            let taken = me.update(cx, |this, cx| this.choose_keys(&event.keystroke, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        self.menu = None;
        self.leave_sheet(cx);
        self.overlay = Some(Overlay::Settings(Prefs {
            page,
            sure: false,
            with_windows: with_windows::is_on(),
            editors: crate::share::editors(),
            words,
            block: crate::lessons::NewBlock::new(window, cx),
            choosing: None,
            _heard: [heard, pressed],
        }));
        cx.notify();
    }

    /// Whether what was pressed was meant to be a new shortcut.
    fn choose_keys(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(Overlay::Settings(prefs)) = &mut self.overlay else {
            return false;
        };
        let Some((name, problem)) = &mut prefs.choosing else {
            return false;
        };
        if stroke.is_modifier_key() {
            return true;
        }
        let name = *name;
        if stroke.key == "escape" {
            prefs.choosing = None;
        } else {
            match keys::choose(name, stroke, &self.settings.keys) {
                Err(why) => *problem = Some(why),
                Ok(keys) => {
                    prefs.choosing = None;
                    self.set_keys(|mine| _ = mine.insert(name.into(), keys), cx);
                }
            }
        }
        cx.notify();
        true
    }

    fn set_keys(&mut self, how: impl FnOnce(&mut keys::Keys), cx: &mut Context<Self>) {
        self.change(|s| how(&mut s.keys), cx);
        keys::bind(&self.settings.keys, cx);
        // Every button says its keys.
        cx.refresh_windows();
    }

    fn terminal_text(&mut self, by: f32, cx: &mut Context<Self>) {
        let size = (self.settings.terminal_text + by).clamp(10., 24.);
        for live in self.live.values() {
            live.terminal.update(cx, |t, cx| t.set_font_size(size, cx));
        }
        self.change(|s| s.terminal_text = size, cx);
    }

    pub fn draw_settings(&self, prefs: &Prefs, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let page = match prefs.page {
            Page::Looks => self.draw_yours(cx).into_any_element(),
            Page::Agents => self.draw_defaults(prefs, cx).into_any_element(),
            Page::Blocks => self.draw_blocks(&prefs.block, cx).into_any_element(),
            Page::Scheduled => self.draw_scheduled(cx).into_any_element(),
            Page::Notices => self.draw_notices(cx).into_any_element(),
            Page::Window => self.draw_window(prefs, cx).into_any_element(),
            Page::Keys => self.draw_keys(prefs, cx).into_any_element(),
            Page::Others => self.draw_others(cx).into_any_element(),
            Page::Storage => self.draw_storage(prefs, cx).into_any_element(),
        };
        let pages = Page::ALL.map(|page| {
            let on = page == prefs.page;
            div()
                .id(page.label())
                .named(page.label(), &p)
                .aria_selected(on)
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(32.))
                .px(px(10.))
                .rounded(px(7.))
                .cursor_pointer()
                .when(on, |d| d.bg(p.select))
                .when(!on, |d| d.text_color(p.muted).hover(|s| s.bg(p.hover)))
                .child(icon(page.icon(), 14., if on { p.text } else { p.muted }))
                .child(page.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Overlay::Settings(prefs)) = &mut this.overlay {
                        (prefs.page, prefs.sure, prefs.choosing) = (page, false, None);
                    }
                    cx.notify();
                }))
        });
        div()
            .flex()
            .h(px(640.))
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(176.))
                    .gap(px(2.))
                    .p(px(12.))
                    .rounded_l(px(11.))
                    .bg(p.side)
                    .border_r_1()
                    .border_color(p.line)
                    .child(
                        Self::sheet_title("Settings")
                            .px(px(10.))
                            .pt(px(10.))
                            .pb(px(12.)),
                    )
                    .children(pages),
            )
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
                            .justify_between()
                            .pl(px(26.))
                            .pr(px(14.))
                            .pt(px(18.))
                            .pb(px(8.))
                            .child(Self::sheet_title(prefs.page.label()))
                            .child(
                                div()
                                    .id("close-settings")
                                    .named("Close the settings", &p)
                                    .p(px(7.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(icon("close", 14., p.muted))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_overlay(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h_0().child(
                            // Each page starts at its top.
                            div()
                                .id(("page", prefs.page as usize))
                                .size_full()
                                .px(px(26.))
                                .pb(px(24.))
                                .child(page)
                                .overflow_y_scrollbar(),
                        ),
                    ),
            )
    }

    /// One choice: what it is, what it means, and the control.
    fn choice(title: &str, help: &str, control: impl IntoElement, p: &Palette) -> Div {
        div()
            .flex()
            // The control goes under its name when both do not fit.
            .flex_wrap()
            .items_center()
            .gap_x(px(20.))
            .gap_y(px(9.))
            .py(px(12.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex_1()
                    .min_w(px(210.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title.to_string()),
                    )
                    .when(!help.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(help.to_string()),
                        )
                    }),
            )
            .child(div().max_w_full().child(control))
    }

    /// The same, to pick one of a few.
    fn pick_one<T: Copy + 'static>(
        &self,
        name: &'static str,
        choices: impl IntoIterator<Item = (impl Into<SharedString>, T, bool)>,
        set: fn(&mut crate::settings::Settings, T),
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let chips: Vec<_> = choices
            .into_iter()
            .enumerate()
            .map(|(i, (label, value, on))| {
                let label: SharedString = label.into();
                let chip = Self::chip((name, i), &label, on, &p)
                    .aria_label(format!("{label}, {name}"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.change(|s| set(s, value), cx)),
                    );
                in_sight(chip)
            })
            .collect();
        div().flex().flex_wrap().gap(px(6.)).children(chips)
    }

    fn on_off(
        &self,
        name: &'static str,
        on: bool,
        flip: fn(&mut crate::settings::Settings),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let row = switch(name, name, on, &p)
            .on_click(cx.listener(move |this, _, _, cx| this.change(flip, cx)));
        in_sight(row)
    }

    fn draw_defaults(&self, prefs: &Prefs, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;
        let usual = self.usual_leader();
        let leaders = self
            .leaders()
            .into_iter()
            .map(|(name, id)| (name, id, id == usual));
        let leaders = self.pick_one("leader", leaders, |s, to| s.leader = to.into(), cx);
        let program = programs::of(usual);
        let list = |all: Choices, chosen: &str| {
            // One of another program is no choice here.
            let known = all.iter().any(|(_, id)| *id == chosen);
            let on = if known {
                chosen.to_string()
            } else {
                String::new()
            };
            all.iter().map(move |(name, id)| (*name, *id, *id == on))
        };
        let models = program.map_or(&[][..], |p| p.models());
        let has_models = !models.is_empty();
        let models = self.pick_one(
            "model",
            list(models, &s.model),
            |s, to| s.model = to.into(),
            cx,
        );
        let efforts = program.map_or(&[][..], |p| p.efforts());
        let has_efforts = !efforts.is_empty();
        let efforts = self.pick_one(
            "effort",
            list(efforts, &s.effort),
            |s, to| s.effort = to.into(),
            cx,
        );
        let phones = programs::all().filter_map(|p| Some((p.name(), p.phone()?)));
        let phones = phones.filter(|(name, _)| self.leaders().iter().any(|(n, _)| n == name));
        let phones: Vec<_> = phones.map(|(name, how)| format!("{name}: {how}")).collect();
        let phones = phones.join(". ");
        let line = [1, 2, 4].map(|n| (n.to_string(), n, s.local_workers == n));
        let line = self.pick_one("local workers", line, |s, to| s.local_workers = to, cx);
        let others = [2, 4, 8, 16].map(|n| (n.to_string(), n, s.other_workers == n));
        let others = self.pick_one("other workers", others, |s, to| s.other_workers = to, cx);
        div()
            .child(small_title("How a session starts", &p).mt_0())
            .child(Self::choice(
                "Who leads",
                "A new session starts with this one",
                leaders,
                &p,
            ))
            .when(has_models, |d| {
                d.child(Self::choice("Model", "", models, &p))
            })
            .when(has_efforts, |d| {
                d.child(Self::choice("Effort", "How long it thinks", efforts, &p))
            })
            .child(Self::choice(
                "Its own copy of the project",
                "On a branch of its own, with a git worktree, so sessions never mix their changes",
                self.on_off("Its own copy", s.own_copy, |s| s.own_copy ^= true, cx),
                &p,
            ))
            .when(!phones.is_empty(), |d| {
                d.child(Self::choice(
                    "On your phone too",
                    &phones,
                    self.on_off("On your phone too", s.phone, |s| s.phone ^= true, cx),
                    &p,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("What every agent should know"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child("Each new session reads it before your first message"),
                            ),
                    )
                    .child(Textarea::new(&prefs.words)),
            )
            .child(small_title("Before it ends", &p))
            .child(Self::choice(
                "Ask for proof before finishing",
                "An agent that changed files without checking them is sent back, twice at most",
                self.on_off(
                    "Ask for proof",
                    s.require_proof,
                    |s| s.require_proof ^= true,
                    cx,
                ),
                &p,
            ))
            .child(Self::choice(
                "Show me the result",
                "Agents end with a short report, and a recording if a page changed",
                self.on_off(
                    "Show me the result",
                    s.ask_report,
                    |s| s.ask_report ^= true,
                    cx,
                ),
                &p,
            ))
            .child(small_title("How many at once", &p))
            .child(Self::choice(
                "Workers at once",
                "With your account. The others wait in line",
                others,
                &p,
            ))
            .child(
                Self::choice(
                    "Local workers at once",
                    "One model fills most computers",
                    line,
                    &p,
                )
                .border_b_0(),
            )
    }

    fn draw_notices(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;
        let any = s.call_me;
        div()
            .child(
                div().pb(px(6.)).text_color(p.muted).child(
                    "Only while you are in another window. Several at once make one notice.",
                ),
            )
            .child(Self::choice(
                "When somebody needs you",
                "A question, a permission or a decision",
                self.on_off("When somebody needs you", any, |s| s.call_me ^= true, cx),
                &p,
            ))
            .when(any, |d| {
                d.child(Self::choice(
                    "When a session finishes",
                    "With its result: proven, failed or without evidence",
                    self.on_off(
                        "When a session finishes",
                        s.call_finished,
                        |s| s.call_finished ^= true,
                        cx,
                    ),
                    &p,
                ))
                .child(Self::choice(
                    "Sound",
                    "The one Windows uses for its notices",
                    self.on_off("Sound", s.sound, |s| s.sound ^= true, cx),
                    &p,
                ))
                .child(
                    Self::choice(
                        "See how it looks",
                        "If nothing appears, Windows is in Do not disturb",
                        button("try", "bell", "Send one", "", false, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.try_notice(cx))),
                        &p,
                    )
                    .border_b_0(),
                )
            })
    }

    fn draw_window(&self, prefs: &Prefs, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;
        let closing = [
            ("Ask me", Closing::Ask),
            ("They go on", Closing::Stay),
            ("They stop", Closing::Leave),
        ];
        let closing = closing.map(|(label, to)| (label, to, s.closing == to));
        let closing = self.pick_one("closing", closing, |s, to| s.closing = to, cx);
        let opens = View::ALL.map(|view| (view.label(), view, s.opens == view));
        let opens = self.pick_one("opens", opens, |s, to| s.opens = to, cx);
        let with_windows = prefs.with_windows;
        div()
            .child(Self::choice(
                "Closing it while agents work",
                match s.closing {
                    Closing::Stay => {
                        "Only the window goes. The icon beside the clock brings it back"
                    }
                    Closing::Ask => "You choose each time",
                    Closing::Leave => "Everything ends, without asking",
                },
                closing,
                &p,
            ))
            .child(Self::choice(
                "Start with Windows",
                "Beside the clock, without opening the window",
                switch("with-windows", "Start with Windows", with_windows, &p).on_click(
                    cx.listener(|this, _, _, cx| {
                        if this.is_demo() {
                            return;
                        }
                        if let Some(Overlay::Settings(prefs)) = &mut this.overlay {
                            match with_windows::set(!prefs.with_windows) {
                                Ok(()) => prefs.with_windows ^= true,
                                Err(why) => this.problem = Some(why),
                            }
                        }
                        cx.notify();
                    }),
                ),
                &p,
            ))
            .child(Self::choice("Opens with", "", opens, &p))
            .when(prefs.editors.len() > 1, |d| {
                let first = prefs.editors[0].1;
                let chosen = Some(&*s.editor).filter(|e| !e.is_empty()).unwrap_or(first);
                let editors = prefs.editors.iter();
                let editors = editors.map(|(name, id)| (*name, *id, chosen == *id));
                let editors = self.pick_one("editor", editors, |s, to| s.editor = to.into(), cx);
                d.child(Self::choice("Code opens in", "", editors, &p))
            })
            .child(Self::choice(
                "Sidebar",
                &format!(
                    "{} shows or hides it. Pull its edge to make it wider",
                    keys::hint("side")
                ),
                self.on_off("Sidebar", s.side_shown, |s| s.side_shown ^= true, cx),
                &p,
            ))
            .child(
                Self::choice(
                    "Terminal text",
                    &format!("{} points", s.terminal_text),
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            Self::chip("smaller", "Smaller", false, &p).on_click(
                                cx.listener(|this, _, _, cx| this.terminal_text(-1., cx)),
                            ),
                        )
                        .child(
                            Self::chip("larger", "Larger", false, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.terminal_text(1., cx))),
                        ),
                    &p,
                )
                .border_b_0(),
            )
    }

    fn draw_keys(&self, prefs: &Prefs, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mine = &self.settings.keys;
        let choosing = prefs.choosing.as_ref();
        let rows = SHORTCUTS.iter().map(|s| {
            let name = s.name;
            let here = choosing.filter(|(at, _)| *at == name);
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(34.))
                .border_b_1()
                .border_color(p.line)
                .child(div().flex_none().child(s.label))
                .child(div().flex_1())
                .when(mine.contains_key(name) && here.is_none(), |d| {
                    d.child(
                        div()
                            .id(("usual", s.label.as_ptr() as usize))
                            .named(format!("Put back the usual keys of: {}", s.label), &p)
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .hover(|s| s.text_color(p.text))
                            .child("Usual")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_keys(|mine| _ = mine.remove(name), cx)
                            })),
                    )
                })
                .child(
                    div()
                        .id(name)
                        .named(format!("Change the keys of: {}", s.label), &p)
                        .cursor_pointer()
                        .min_w(px(54.))
                        .flex()
                        .justify_center()
                        .px(px(8.))
                        .h(px(23.))
                        .items_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(if here.is_some() { p.text } else { p.line })
                        .text_size(px(12.))
                        .hover(|s| s.bg(p.hover))
                        .child(match here {
                            Some(_) => "Press the new keys".to_string(),
                            None => keys::hint(name),
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Overlay::Settings(prefs)) = &mut this.overlay {
                                prefs.choosing = Some((name, None));
                            }
                            cx.notify();
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        let half = rows.len().div_ceil(2);
        let mut rows = rows.into_iter();
        let first: Vec<_> = rows.by_ref().take(half).collect();
        let also = |keys: &str, what: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(key_hint(keys, &p))
                .child(what.to_string())
        };
        div()
            .child(
                // Why the last keys could not be, in the same place, so nothing moves.
                match choosing.and_then(|(_, why)| why.as_ref()) {
                    Some(why) => div()
                        .pb(px(10.))
                        .text_color(p.text)
                        .child(format!("{why}. Press others, or Esc")),
                    None => div().pb(px(10.)).text_color(p.muted).child(
                        "Press the keys on the right to change them. Esc leaves them as they are.",
                    ),
                },
            )
            .child(
                div()
                    .flex()
                    .gap(px(32.))
                    .child(div().flex_1().min_w_0().children(first))
                    .child(div().flex_1().min_w_0().children(rows)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(18.))
                    .gap_y(px(8.))
                    .pt(px(18.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(also("Up Down", "The claims of a task"))
                    .child(also("Left Right", "The steps of the Timeline"))
                    .child(also("Tab", "The next control"))
                    .child(also("Esc", "Close what is open"))
                    .child(also("F6", "Out of a terminal or a page"))
                    .child(also("Ctrl Shift K", "Find, from a terminal"))
                    .child(also("Ctrl Shift N", "New session, from a terminal")),
            )
            .when(!mine.is_empty(), |d| {
                d.child(
                    div().flex().pt(px(16.)).child(
                        button(
                            "all-usual",
                            "again",
                            "Put back all the usual ones",
                            "",
                            false,
                            &p,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.set_keys(|mine| mine.clear(), cx)),
                        ),
                    ),
                )
            })
    }

    fn draw_storage(&self, prefs: &Prefs, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;
        let sure = prefs.sure;
        let days = [
            (7, "7 days"),
            (30, "30 days"),
            (90, "90 days"),
            (365, "1 year"),
        ];
        let days = days.map(|(n, label)| (label, n, s.keep_days == n));
        let days = self.pick_one("days", days, |s, to| s.keep_days = to, cx);
        let folder = self.data.clone();
        div()
            .child(Self::choice(
                "Keep finished work",
                "Then it is forgotten",
                days,
                &p,
            ))
            .child(Self::choice(
                "Your history stays on this computer",
                &self.data.display().to_string(),
                button("folder", "folder", "Open the folder", "", false, &p)
                    .on_click(move |_, _, cx| cx.reveal_path(&folder)),
                &p,
            ))
            .child(
                Self::choice(
                    "Forget everything",
                    "Sessions, evidence, pictures, copies of files and what the browser here knows. Your projects and your settings stay",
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
                    .on_click(cx.listener(|this, _, window, cx| {
                        match &mut this.overlay {
                            Some(Overlay::Settings(prefs)) if !prefs.sure => prefs.sure = true,
                            _ => {
                                if let Some(recorder) = &this.recorder {
                                    recorder.wipe();
                                }
                                this.forget_copies();
                                this.forget_web(cx);
                                this.close_overlay(window, cx);
                            }
                        }
                        cx.notify();
                    })),
                    &p,
                )
                .border_b_0(),
            )
    }
}
