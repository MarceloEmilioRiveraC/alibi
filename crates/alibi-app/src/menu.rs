//! The small menu of a row, the name of a session, and the way back after hiding something.

use alibi_core::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::Filter;
use crate::app::{Alibi, View};
use crate::keys::hint;
use crate::overlay::Overlay;
use crate::remarks::Remark;
use crate::sidebar::project_badge;
use crate::theme::px;
use crate::theme::*;
use crate::tree::By;
use crate::ui::*;

/// What a menu is about.
#[derive(Clone, Copy, PartialEq)]
pub enum Of {
    Session(Id),
    Project(Id),
    Sorting,
}

pub struct Menu {
    of: Of,
    at: Point<Pixels>,
    pub focus: FocusHandle,
}

/// Something that can be taken back for a moment.
#[derive(Clone)]
pub enum Undo {
    Archived(Id),
    Accepted(Id),
    /// What the agent of this work is about to be told.
    Answered(Id, String),
    /// Work that went back to this agent. It reads it at once, so there is no way back.
    Sent(Id),
    /// The proof is in the clipboard, which is only worth saying.
    Copied,
    /// These files of a folder are as they were before. The name is of how they were until then.
    WentBack(std::path::PathBuf, String, Vec<String>),
    /// A comment on a line that was taken away.
    Unsaid(Id, Remark),
    /// Accepting this needs a second word, for this reason.
    Sure(Id, String),
    /// Something that is only worth saying.
    Said(String),
}

impl Undo {
    fn can(&self) -> bool {
        matches!(
            self,
            Self::Archived(_)
                | Self::Accepted(_)
                | Self::Answered(..)
                | Self::Unsaid(..)
                | Self::WentBack(..)
        )
    }
}

/// How many steps back there are.
const STEPS: usize = 100;

/// How long there is to change your mind.
pub const REGRET: Millis = 5_000;

impl Alibi {
    /// Says what was just done, and remembers how to take it back.
    pub fn did(&mut self, what: Undo) {
        if what.can() {
            if self.done.len() == STEPS {
                self.done.remove(0);
            }
            self.done.push(what.clone());
        }
        self.undo = Some((what, now()));
    }

    /// Whether the user was already told why this should not be accepted without a thought. Two
    /// presses in one breath are one.
    pub fn is_sure(&self, task: Id, why: &str) -> bool {
        let said = self.undo.as_ref();
        said.is_some_and(|(undo, at)| {
            matches!(undo, Undo::Sure(id, told) if *id == task && told == why)
                && (300..REGRET).contains(&(now() - at))
        })
    }

    pub fn open_menu(
        &mut self,
        of: Of,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.menu = Some(Menu { of, at, focus });
        cx.stop_propagation();
        cx.notify();
    }

    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.take_keys(window, cx);
            cx.notify();
        }
    }

    pub fn open_earlier(&mut self, cx: &mut Context<Self>) {
        self.filter = Filter::Earlier;
        self.terminal = None;
        self.show(View::Agents, cx);
    }

    /// Why a session cannot be hidden, if it cannot.
    fn keeps_it(&self, id: Id) -> Option<&'static str> {
        if !self.is_demo() && self.is_open(id) {
            return Some("It is open");
        }
        match self.now_all.family(id) {
            Standing::Working => Some("It is working"),
            s if s.is_pending() => Some("It has work to review"),
            _ => None,
        }
    }

    fn archive(&mut self, id: Id, cx: &mut Context<Self>) {
        self.change(
            |s| {
                s.arranged.archived.insert(id);
                s.arranged.pinned.remove(&id);
            },
            cx,
        );
        if self.work == Some(id) {
            self.work = None;
        }
        self.did(Undo::Archived(id));
    }

    /// Work that was accepted waits for review again. Gives what to say of it.
    pub fn unaccept(&mut self, id: Id, cx: &mut Context<Self>) -> Option<String> {
        let mut task = self.world.tasks.get(&id)?.clone();
        let what = format!("\u{201c}{}\u{201d} is not accepted any more.", task.title);
        task.reviewed_at = None;
        task.outcome = None;
        self.stamped = None;
        self.record(vec![Change::Task(task)]);
        self.done
            .retain(|u| !matches!(u, Undo::Accepted(of) if *of == id));
        self.open_task(id, cx);
        Some(what)
    }

    pub fn take_back(&mut self, cx: &mut Context<Self>) {
        // What was just said cannot be taken back, and the user does not mean something older.
        if let Some((last, at)) = &self.undo
            && !last.can()
            && !matches!(last, Undo::Said(_))
            && now() - at < REGRET
        {
            return;
        }
        self.undo = None;
        let what = match self.done.pop() {
            Some(Undo::Archived(id)) => {
                self.change(|s| _ = s.arranged.archived.remove(&id), cx);
                let name = self.world.agents.get(&id).map(|a| a.name.clone());
                name.map(|name| format!("\u{201c}{name}\u{201d} is in the list again."))
            }
            Some(Undo::Accepted(id)) => self.unaccept(id, cx),
            Some(Undo::Answered(id, _)) => {
                self.unsent.remove(&id);
                self.problem = None;
                Some("Not sent. The question waits for you.".to_string())
            }
            Some(Undo::Unsaid(task, remark)) => {
                self.remarks.entry(task).or_default().push(remark);
                self.keep_words(cx);
                Some("The comment is there again.".to_string())
            }
            Some(Undo::WentBack(folder, copy, files)) => {
                self.travel(None, folder, copy, files, cx);
                None
            }
            _ => None,
        };
        self.stamped = None;
        if let Some(what) = what {
            self.did(Undo::Said(what));
        }
        cx.notify();
    }

    pub fn undo_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let (undo, at) = self
            .undo
            .as_ref()
            .filter(|(_, at)| self.now - at < REGRET)?;
        let at = *at;
        let text = match undo {
            Undo::Archived(_) => "Archived. Find it in Agents, Earlier.".to_string(),
            Undo::Accepted(id) => match self.world.tasks.get(id) {
                Some(t) => format!(
                    "Accepted \u{201c}{}\u{201d}.",
                    crate::ui::short(&t.title, 40)
                ),
                None => "Accepted.".to_string(),
            },
            Undo::Answered(_, answer) => {
                format!("Sending \u{201c}{}\u{201d}.", crate::ui::short(answer, 40))
            }
            Undo::Unsaid(..) => "Comment removed.".to_string(),
            Undo::WentBack(_, _, files) => {
                format!(
                    "{} as before this work.",
                    count(files.len(), "file", "files")
                )
            }
            Undo::Sure(_, why) => {
                format!(
                    "{why} Press {} again to accept it like this.",
                    hint("accept")
                )
            }
            Undo::Said(what) => what.clone(),
            Undo::Copied => "Copied. Paste it in a pull request or a message.".to_string(),
            Undo::Sent(agent) => {
                let name = self
                    .world
                    .agents
                    .get(agent)
                    .map_or("the agent", |a| &a.name);
                format!("Sent back to {name}. It comes here again when it is done.")
            }
        };
        let can = undo.can();
        Some(
            div()
                .absolute()
                // Over the buttons at the foot of Review.
                .bottom(px(match self.view {
                    crate::app::View::Review => 104.,
                    _ => 44.,
                }))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(crate::motion::drop_in(
                    div()
                        .relative()
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .pl(px(16.))
                        .pr(px(if can { 8. } else { 16. }))
                        .py(px(7.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.select)
                        .shadow_lg()
                        .child(text)
                        .when(can, |d| {
                            d.child(
                                button("undo", "back", "Undo", &hint("undo"), false, &p)
                                    .h(px(28.))
                                    .on_click(cx.listener(|this, _, _, cx| this.take_back(cx))),
                            )
                        }),
                    ("undo-in", at as u64),
                ))
                .into_any_element(),
        )
    }

    // ---- the name of a session

    pub fn open_rename(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.world.agents.get(&id).map(|a| a.name.clone()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        let heard = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.rename(window, cx);
            }
        });
        self.leave_sheet(cx);
        self.overlay = Some(Overlay::Rename {
            session: id,
            name: input,
            _heard: heard,
        });
        cx.notify();
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Rename { session, name, .. }) = &self.overlay else {
            return;
        };
        let (id, name) = (*session, name.read(cx).value().trim().to_string());
        let Some(agent) = self
            .world
            .agents
            .get(&id)
            .filter(|_| !name.is_empty())
            .cloned()
        else {
            return;
        };
        self.change(
            |s| {
                s.arranged.names.insert(id, name.clone());
            },
            cx,
        );
        self.record(vec![Change::Agent(Agent { name, ..agent })]);
        self.close_overlay(window, cx);
    }

    pub fn draw_rename(&self, name: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(24.))
            .child(Self::sheet_title("Name of the session"))
            .child(Input::new(name))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(button("no", "close", "Cancel", "Esc", false, &p).on_click(
                        cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                    ))
                    .child(
                        button("rename", "seal", "Save", "Enter", true, &p)
                            .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                    ),
            )
    }

    // ---- drawing

    pub fn draw_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let menu = self.menu.as_ref()?;
        let mut list = div()
            .id("menu")
            .role(Role::Menu)
            .aria_label("Menu")
            .key_context("Menu")
            .track_focus(&menu.focus)
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(196.))
            .p(px(5.))
            .rounded(px(10.))
            .border_1()
            .border_color(p.line)
            .bg(p.side)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_menu(window, cx)));
        let item = |id: &'static str, mark: &str, text: &str| {
            div()
                .id(id)
                .named(text.to_string(), &p)
                .role(Role::MenuItem)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(9.))
                .py(roomy(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.select))
                .child(match mark {
                    "" => div().w(px(14.)).into_any_element(),
                    mark => icon(mark, 14., p.muted).into_any_element(),
                })
                .child(text.to_string())
        };
        match menu.of {
            Of::Sorting => {
                list = list.children(By::ALL.map(|by| {
                    let on = self.settings.arranged.by == by;
                    item(by.label(), if on { "seal" } else { "" }, by.label()).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.change(|s| s.arranged.by = by, cx);
                        }),
                    )
                }));
            }
            Of::Session(id) => {
                let pinned = self.settings.arranged.pinned.contains(&id);
                let hidden = self.settings.arranged.archived.contains(&id);
                let kept = self.keeps_it(id);
                list = list
                    .child(
                        item("m-pin", "pin", if pinned { "Unpin" } else { "Pin" }).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.close_menu(window, cx);
                                this.change(
                                    |s| {
                                        if !s.arranged.pinned.remove(&id) {
                                            s.arranged.pinned.insert(id);
                                        }
                                    },
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(item("m-name", "note", "Rename").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.open_rename(id, window, cx);
                        },
                    )))
                    .when(self.can_go_to_phone(id), |d| {
                        d.child(
                            item("m-phone", "phone", "Follow it on your phone").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.close_menu(window, cx);
                                    this.follow_on_phone(id, window, cx);
                                }),
                            ),
                        )
                    })
                    .child(match kept {
                        Some(why) => div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(9.))
                            .py(roomy(6.))
                            .text_color(p.muted)
                            .child(icon("ring", 14., p.muted.opacity(0.5)))
                            .child(format!("Archive ({})", why.to_lowercase()))
                            .into_any_element(),
                        None => item(
                            "m-archive",
                            "ring",
                            if hidden {
                                "Take out of the archive"
                            } else {
                                "Archive"
                            },
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            if hidden {
                                this.change(|s| _ = s.arranged.archived.remove(&id), cx);
                            } else {
                                this.archive(id, cx);
                            }
                        }))
                        .into_any_element(),
                    });
            }
            Of::Project(id) => {
                let project = self.world.projects.get(&id)?;
                let (path, name) = (project.path.clone(), project.name.clone());
                let chosen = self.project_colour(project) % BADGES.len();
                let folder = std::path::PathBuf::from(&path);
                list = list
                    .child(
                        item("m-new", "plus", "New session here").on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.close_menu(window, cx);
                                this.new_session(window, cx);
                                if let Some(Overlay::New { folder: at, .. }) = &mut this.overlay {
                                    *at = Some(folder.clone());
                                }
                            },
                        )),
                    )
                    .child(
                        div()
                            .px(px(9.))
                            .pt(px(9.))
                            .pb(px(5.))
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child("Colour"),
                    )
                    .child(div().flex().gap(px(6.)).px(px(8.)).pb(px(7.)).children(
                        (0..BADGES.len()).map(|colour| {
                            let path = path.clone();
                            self.colour_choice(&name, colour, colour == chosen, &p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let path = path.clone();
                                    this.close_menu(window, cx);
                                    this.change(
                                        |s| {
                                            s.arranged.colours.insert(path, colour);
                                        },
                                        cx,
                                    );
                                }))
                        }),
                    ));
            }
        }
        Some(
            deferred(
                anchored()
                    .position(menu.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    pub fn colour_choice(&self, name: &str, colour: usize, on: bool, p: &Palette) -> Stateful<Div> {
        const NAMES: [&str; 6] = ["Coral", "Pink", "Violet", "Sky", "Yellow", "Grey"];
        div()
            .id(("colour", colour))
            .named(format!("{} for {name}", NAMES[colour % NAMES.len()]), p)
            .aria_selected(on)
            .p(px(2.))
            .rounded(px(9.))
            .border_2()
            .border_color(if on { p.text } else { p.text.opacity(0.) })
            .cursor_pointer()
            .child(project_badge(name, colour, 22.))
            .when(!on, |d| d.hover(|s| s.border_color(p.muted)))
    }
}
