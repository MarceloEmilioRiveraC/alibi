//! What opens over the window: find or run, a new session, settings, and the note sent back
//! to an agent. Also the first screen, when there is nothing yet.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use alibi_agents::programs::{self, Choices, Program};
use alibi_core::*;
use gpui_kit::component::input::{
    Input, InputEvent, InputState, Position, Textarea, TextareaState,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::app::{Alibi, View};
use crate::commit::Commit;
use crate::keys::hint;
use crate::live::{Start, folder_name, returned};
use crate::menu::Undo;
use crate::motion::drop_in;
use crate::prefs::{Page, Prefs};
use crate::remarks::Spot;
use crate::schedule::{DAYS, Often, Scheduled, TIMES, read_time};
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
        effort: usize,
        /// The id of a program, or `LOCAL`.
        leader: &'static str,
        own_copy: bool,
        phone: bool,
        chrome: bool,
        /// The projects in the folder, when it is not one itself.
        inside: Vec<PathBuf>,
        /// They pressed Start and there was nothing to start with.
        empty: bool,
        /// What to do, for those without a terminal to say it in.
        task: Entity<TextareaState>,
        /// Its place in `TIMES`, the day of the week and the time, for one that begins by itself.
        when: usize,
        day: usize,
        hour: Entity<InputState>,
        _heard: Subscription,
    },
    Settings(Prefs),
    Commit(Commit),
    Back(crate::back::Back),
    How,
    /// How much of each account is used.
    Usage,
    /// The window closes while agents work.
    Leaving,
    Rename {
        session: Id,
        name: Entity<InputState>,
        _heard: Subscription,
    },
}

/// A model on this computer leads. Alibi runs it, so it has no terminal.
pub const LOCAL: &str = "local";
const ABOUT_LOCAL: &str = "Free and private, with Ollama or LM Studio. Small models lead worse than they work: give \
                           them short tasks.";

/// Something written and not sent yet.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Draft {
    /// To send the work of a task back, or to answer what it asks.
    Note(Id, bool),
    Letter(Id),
    /// What a commit of that work says.
    Commit(Id),
    /// What Alibi had written for that commit, to know what the user changed.
    Made(Id),
    /// About a line of what a task changed.
    Remark(Id, Spot),
}

/// Where the usual choice is in a list.
fn usual(all: Choices, chosen: &str) -> usize {
    all.iter().position(|(_, id)| *id == chosen).unwrap_or(0)
}

/// What to tell the program, from a place in its list. Empty is what it does by itself.
fn told(all: Choices, at: usize) -> String {
    all.get(at).map_or(String::new(), |(_, id)| id.to_string())
}

#[derive(Clone)]
enum Run {
    Task(Id),
    Agent(Id),
    Answer(Id),
    View(View),
    New,
    Settings(Page),
    How,
    Browse,
    Theme(&'static str),
    /// Something to do with the work on the page.
    Do(Deed),
}

#[derive(Clone, Copy)]
enum Deed {
    Accept,
    SendBack,
    CheckAgain,
    CopyProof,
    Commit,
    GoBack,
    Editor,
}

struct Item {
    icon: &'static str,
    label: String,
    detail: String,
    run: Run,
}

/// Whether git follows this folder.
fn in_git(folder: &Path) -> bool {
    folder.ancestors().any(|f| f.join(".git").exists())
}

/// The projects right inside a folder that is not one itself.
fn projects_in(folder: &Path) -> Vec<PathBuf> {
    const MOST: usize = 8;
    if in_git(folder) {
        return Vec::new();
    }
    let inside = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let inside = inside.map(|f| f.path()).filter(|f| f.join(".git").exists());
    let mut inside: Vec<PathBuf> = inside.collect();
    let changed = |f: &PathBuf| {
        let at = f.join(".git/index").metadata().and_then(|m| m.modified());
        std::cmp::Reverse(at.ok())
    };
    // The ones used last first.
    inside.sort_by_cached_key(changed);
    inside.truncate(MOST);
    inside
}

impl Alibi {
    pub fn is_writing(&self) -> bool {
        self.note.is_some()
    }

    /// Before another sheet comes, or none: what is written in this one is kept.
    pub fn leave_sheet(&mut self, cx: &mut Context<Self>) {
        if let Some(Overlay::New { name, task, .. }) = &self.overlay {
            let blank =
                name.read(cx).value().trim().is_empty() && task.read(cx).value().trim().is_empty();
            self.kept_new.extend(self.overlay.take().filter(|_| !blank));
        }
        match self.overlay.take() {
            Some(Overlay::Settings(_)) => self.change(|_| {}, cx),
            Some(Overlay::Commit(commit)) => self.keep_commit(&commit, cx),
            _ => {}
        }
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_sheet(cx);
        self.put_aside(cx);
        self.take_keys(window, cx);
        cx.notify();
    }

    /// Closing by mistake, or going to look at something else, does not throw away what somebody
    /// wrote.
    pub fn put_aside(&mut self, cx: &App) {
        self.put_remark_aside(cx);
        // What was asked about one page is not answered in another.
        if matches!(self.undo, Some((Undo::Sure(..), _))) {
            self.undo = None;
        }
        if let (Some(note), Some(task)) = (self.note.take(), self.task) {
            let text = note.read(cx).value().to_string();
            // What Alibi wrote itself is written again the next time, as things are then.
            if self.note_made.take().as_ref() != Some(&text) {
                self.drafts
                    .insert(Draft::Note(task, self.note_answers), text);
            }
        }
        if let Some((agent, letter)) = self.letter.take() {
            let text = letter.read(cx).value().to_string();
            self.drafts.insert(Draft::Letter(agent), text);
        }
        self.drafts.retain(|_, text| !text.trim().is_empty());
        self.keep_words(cx);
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
        self.leave_sheet(cx);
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
            let how = match self.world.decision(a.id) {
                Some(_) => "Decide",
                None => "Answer",
            };
            items.push(item("question", &asked, how.into(), Run::Answer(a.id)));
        }
        for (t, v) in self.world.review_queue() {
            items.push(item(
                verdict_name(v),
                &t.title,
                verdict_word(v).into(),
                Run::Task(t.id),
            ));
        }
        let here = self.task.filter(|_| self.view == View::Review);
        if let Some(task) = here.and_then(|id| self.world.tasks.get(&id)) {
            let deeds = [
                ("seal", "Accept", hint("accept"), Deed::Accept),
                ("back", "Send back", hint("send_back"), Deed::SendBack),
                (
                    "again",
                    "Check again",
                    hint("check_again"),
                    Deed::CheckAgain,
                ),
                ("copy", "Copy the proof of", String::new(), Deed::CopyProof),
                ("commit", "Commit", String::new(), Deed::Commit),
                ("back", "Go back on", String::new(), Deed::GoBack),
                ("open", "Open the code of", String::new(), Deed::Editor),
            ];
            for (icon, label, key, deed) in deeds {
                let label = format!("{label} \u{201c}{}\u{201d}", task.title);
                items.push(item(icon, &label, key, Run::Do(deed)));
            }
        }
        items.push(item("plus", "New session", hint("new"), Run::New));
        for (view, key) in View::ALL
            .into_iter()
            .zip(["work", "review", "agents", "timeline"])
        {
            items.push(item(
                "open",
                &format!("Go to {}", view.label()),
                hint(key),
                Run::View(view),
            ));
        }
        items.push(item(
            "gear",
            "Settings, how it looks",
            hint("settings"),
            Run::Settings(Page::Looks),
        ));
        for (icon, label, key, page) in [
            ("terminal", "How sessions start", "", Page::Agents),
            ("bell", "Notices and sound", "", Page::Notices),
            (
                "window",
                "Closing, and starting with Windows",
                "",
                Page::Window,
            ),
            ("keys", "Shortcuts", "keys", Page::Keys),
            ("open", "Let other agents in", "", Page::Others),
            ("folder", "History on this computer", "", Page::Storage),
        ] {
            let key = if key.is_empty() {
                String::new()
            } else {
                hint(key)
            };
            items.push(item(icon, label, key, Run::Settings(page)));
        }
        items.push(item(
            "window",
            "Open a page in Alibi",
            String::new(),
            Run::Browse,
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
        // Whose work waits for review is above already, as that work.
        let queue = self.world.review_queue();
        let shown = |a: &Agent| {
            queue
                .iter()
                .any(|(t, _)| t.agent_id == a.id && t.title == a.name)
        };
        let accepted = self.world.tasks.values().rev();
        let words: Vec<String> = (query.to_lowercase().split_whitespace())
            .map(Into::into)
            .collect();
        // To look at the files of all of them on every key would take too long.
        let named = |t: &alibi_core::Task| {
            let title = t.title.to_lowercase();
            !words.is_empty() && words.iter().all(|w| title.contains(w))
        };
        let accepted = accepted.filter(|t| t.accepted_at().is_some()).enumerate();
        let accepted = accepted.filter(|(i, t)| *i < 60 || named(t));
        for (_, t) in accepted.take(120) {
            let verdict = t.accepted_as().unwrap_or_else(|| self.world.verdict(t));
            let state = match verdict {
                Verdict::Proven => "Accepted".to_string(),
                v => format!("Accepted, {}", verdict_word(v).to_lowercase()),
            };
            items.push(item(
                verdict_name(verdict),
                &t.title,
                state,
                Run::Task(t.id),
            ));
        }
        for a in self.world.agents.values().rev().filter(|a| !shown(a)) {
            let state = format!("Agent, {}", state_word(a.state).to_lowercase());
            items.push(item("terminal", &a.name, state, Run::Agent(a.id)));
        }
        // One or two letters are in the name of every file.
        let files = query.trim().len() > 2;
        items.retain(|i| {
            let also = match i.run {
                Run::Settings(page) => page.words().to_string(),
                Run::Task(id) if files => self.files_of(self.world.tasks[&id].agent_id),
                Run::Agent(id) if files && self.is_open(id) => self.files_of(id),
                _ => String::new(),
            };
            let with = match i.run {
                Run::Agent(id) => self.world.agents.get(&id).map(who).unwrap_or_default(),
                _ => String::new(),
            };
            let text = format!("{} {} {also} {with}", i.label, i.detail).to_lowercase();
            words.iter().all(|w| text.contains(w))
        });
        items
    }

    /// The files an agent changed, to look among them.
    fn files_of(&self, agent: Id) -> String {
        let events = self.world.events(agent).iter();
        let edits = events.filter(|e| e.kind == EventKind::Edit);
        let paths: BTreeSet<&str> = edits.filter_map(|e| e.path.as_deref()).collect();
        paths.into_iter().collect::<Vec<_>>().join(" ")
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
            Run::Settings(page) => self.open_settings(page, window, cx),
            Run::Browse => self.browse(None, window, cx),
            Run::How => self.open_how(cx),
            Run::Theme(name) => self.set_theme(name, cx),
            Run::Do(deed) => match deed {
                Deed::Accept => self.stamp(cx),
                Deed::SendBack => self.write_back(window, cx),
                Deed::CheckAgain => self.check_again(cx),
                Deed::CopyProof => self.task.into_iter().for_each(|id| self.copy_proof(id, cx)),
                Deed::Commit => {
                    if let Some(id) = self.task {
                        self.open_commit(id, window, cx);
                    }
                }
                Deed::GoBack => self.task.into_iter().for_each(|id| self.open_back(id, cx)),
                Deed::Editor => {
                    let by = self.task.and_then(|id| self.world.tasks.get(&id));
                    if let Some(by) = by.map(|t| t.agent_id) {
                        self.open_in_editor(by, None, cx);
                    }
                }
            },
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
        self.leave_sheet(cx);
        self.look_for_programs();
        if let Some(kept) = self.kept_new.pop() {
            if let Overlay::New { name, .. } = &kept {
                name.update(cx, |n, cx| n.focus(window, cx));
            }
            self.overlay = Some(kept);
            return cx.notify();
        }
        let (called, asked) = self.kept_words.pop().unwrap_or_default();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What is it for? Optional")
                .default_value(called)
        });
        name.update(cx, |n, cx| n.focus(window, cx));
        let heard = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.start_new(window, cx);
            }
        });
        let folder = self.settings.recent.first().cloned();
        self.overlay = Some(Overlay::New {
            name,
            folder: folder.clone(),
            model: 0,
            effort: 0,
            leader: self.usual_leader(),
            own_copy: self.settings.own_copy,
            phone: self.settings.phone,
            chrome: false,
            inside: folder.as_deref().map(projects_in).unwrap_or_default(),
            empty: false,
            task: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .placeholder("What has to be true when it is done?")
                    .default_value(asked)
            }),
            when: 0,
            day: 0,
            hour: cx.new(|cx| InputState::new(window, cx).default_value("09:00")),
            _heard: heard,
        });
        self.lead_with(self.usual_leader());
        cx.notify();
    }

    pub fn look_for_programs(&mut self) {
        self.installed = match self.is_demo() {
            true => programs::all().map(|p| p.id()).collect(),
            false => programs::installed(),
        };
    }

    /// Who leads a new session if nobody says another. One that is not here cannot.
    pub fn usual_leader(&self) -> &'static str {
        match self.settings.leader == LOCAL {
            true => LOCAL,
            false => self.usual_program().id(),
        }
    }

    /// The one with a terminal that the user chose, or the first one that is here.
    pub fn usual_program(&self) -> &'static dyn Program {
        let chosen = Some(self.settings.leader.as_str());
        let chosen = chosen.filter(|id| self.installed.contains(id));
        let id = chosen.or(self.installed.first().copied());
        id.and_then(programs::of).unwrap_or(programs::first())
    }

    /// Chooses who leads in the open sheet. Each one has models and efforts of its own.
    fn lead_with(&mut self, id: &'static str) {
        let program = programs::of(id);
        let models = program.map_or(&[][..], |p| p.models());
        let efforts = program.map_or(&[][..], |p| p.efforts());
        let usual = (
            usual(models, &self.settings.model),
            usual(efforts, &self.settings.effort),
        );
        if let Some(Overlay::New {
            leader,
            model,
            effort,
            ..
        }) = &mut self.overlay
        {
            (*leader, (*model, *effort)) = (id, usual);
        }
    }

    /// In the open sheet, one that can begin by itself, and when: a place in `TIMES`.
    pub fn with_a_terminal(&mut self, at: usize) {
        self.lead_with(self.usual_program().id());
        if let Some(Overlay::New { when, .. }) = &mut self.overlay {
            *when = at;
        }
    }

    /// Lets a program tell Alibi what it does, which the user has just accepted.
    fn connect(&mut self, program: &'static dyn Program, cx: &mut Context<Self>) {
        let Some(piece) = program.piece().filter(|_| !self.connecting) else {
            return;
        };
        self.connecting = true;
        let adding = cx.background_spawn(async move { piece.add() });
        cx.spawn(async move |this, cx| {
            let added = adding.await;
            let _ = this.update(cx, |this, cx| {
                this.connecting = false;
                this.problem = added.err();
                if this.problem.is_none() {
                    let said = format!("{} tells Alibi what it does now.", program.name());
                    this.did(crate::menu::Undo::Said(said));
                }
                cx.notify();
            });
        })
        .detach();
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
                if let Some(Overlay::New { folder, inside, .. }) = &mut this.overlay {
                    *folder = paths.into_iter().next();
                    *inside = folder.as_deref().map(projects_in).unwrap_or_default();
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
            effort,
            leader,
            own_copy,
            phone,
            chrome,
            empty,
            task,
            when,
            day,
            hour,
            ..
        }) = &mut self.overlay
        else {
            return;
        };
        let Some(folder) = folder.clone() else {
            return self.choose_folder(window, cx);
        };
        // Without git there is nothing to copy from, and the sheet says so.
        let own_copy = *own_copy && in_git(&folder);
        let (phone, chrome) = (*phone, *chrome);
        let Some(program) = programs::of(leader) else {
            let words = task.clone();
            let task = task.read(cx).value().trim().to_string();
            if task.is_empty() {
                *empty = true;
                words.update(cx, |t, cx| t.focus(window, cx));
                return cx.notify();
            }
            let name = name.read(cx).value().trim().to_string();
            self.settings.used(&folder);
            self.settings.save(&self.data);
            let sheet = self.on_its_way();
            self.start_lead(sheet, folder, name, task, own_copy);
            return self.close_overlay(window, cx);
        };
        let (model, effort) = (
            told(program.models(), *model),
            told(program.efforts(), *effort),
        );
        if let Some(often) = Often::chosen(*when, *day) {
            let said = task.read(cx).value().trim().to_string();
            let Some(minute) = read_time(&hour.read(cx).value()) else {
                hour.update(cx, |h, cx| h.focus(window, cx));
                return cx.notify();
            };
            if said.is_empty() {
                *empty = true;
                task.update(cx, |t, cx| t.focus(window, cx));
                return cx.notify();
            }
            let name = match name.read(cx).value().trim() {
                "" => short(said.lines().next().unwrap_or_default(), 40),
                name => name.to_string(),
            };
            let scheduled = Scheduled {
                id: new_id(),
                name,
                folder: folder.clone(),
                program: program.id().into(),
                task: said,
                model,
                effort,
                own_copy,
                phone,
                often,
                minute,
                on: true,
                since: now(),
                slot: 0,
                session: None,
                problem: None,
            };
            self.overlay = None;
            self.keep_words(cx);
            self.settings.used(&folder);
            self.change(|s| s.scheduled.push(scheduled), cx);
            return self.open_settings(Page::Scheduled, window, cx);
        }
        let start = Start {
            folder,
            program,
            name: name.read(cx).value().to_string(),
            model: Some(model).filter(|m| !m.is_empty()),
            prompt: Some(task.read(cx).value().trim().to_string()).filter(|t| !t.is_empty()),
            phone,
            chrome,
            effort,
            again: None,
        };
        if !own_copy {
            // The sheet is done, unless it does not start.
            let sheet = self.overlay.take();
            if !self.start_session(start, window, cx) {
                self.overlay = sheet;
            }
            return self.keep_words(cx);
        }
        self.problem = None;
        // Git may take a while with a big project.
        let worktrees = self.data.join("worktrees");
        let (from, name) = (start.folder.clone(), start.name.clone());
        let copy =
            cx.background_spawn(async move { crate::crew::own_place(&from, &worktrees, &name) });
        let sheet = self.on_its_way();
        self.close_overlay(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let copy = copy.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let there = match copy {
                    Ok(copy) => {
                        let folder = copy.folder;
                        this.start_session(Start { folder, ..start }, window, cx)
                    }
                    Err(why) => {
                        this.problem = Some(why);
                        false
                    }
                };
                this.arrived(sheet, there);
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the open sheet with the sessions that are on their way.
    fn on_its_way(&mut self) -> Id {
        let id = new_id();
        self.starting
            .extend(self.overlay.take().map(|sheet| (id, sheet)));
        id
    }

    /// The session of that sheet is there, or it is not and the next New session has the sheet.
    pub fn arrived(&mut self, sheet: Id, there: bool) {
        let sheet = self.starting.remove(&sheet);
        self.kept_new.extend(sheet.filter(|_| !there));
        self.moved = true;
    }

    /// Whether the user is in the middle of something that must not lose the keyboard.
    pub fn is_composing(&self) -> bool {
        self.typing
            || self.overlay.is_some()
            || self.note.is_some()
            || self.letter.is_some()
            || self.remarking.is_some()
    }

    // ---- send back

    pub fn write_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task.is_some_and(|id| self.is_answering(id)) {
            return cx.notify();
        }
        self.keep_half_said(cx);
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)) else {
            return;
        };
        // Proven work goes back because of something only the user knows.
        let text = match self.world.verdict(task) {
            Verdict::Proven => String::new(),
            _ => returned(&self.world, task),
        };
        let draft = self.drafts.remove(&Draft::Note(task.id, false));
        let made = draft.is_none().then(|| text.clone());
        self.write_note(draft.unwrap_or(text), false, window, cx);
        self.note_made = made;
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
        self.undo = None;
        // What was half written the last time, if it was not sent.
        let text = (self.task.map(|id| Draft::Note(id, answers)))
            .and_then(|key| self.drafts.remove(&key))
            .unwrap_or(text);
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                // A short window keeps room for the buttons.
                .rows(
                    match window.viewport_size().height < px(620.)
                        && window.viewport_size().width >= px(1120.)
                    {
                        true => 3,
                        false => 7,
                    },
                )
                .default_value(text.clone())
        });
        note.update(cx, |n, cx| {
            n.focus(window, cx);
            // To go on from what is there.
            let last = text.lines().last().unwrap_or_default().chars().count();
            let end = Position::new(text.lines().count().saturating_sub(1) as u32, last as u32);
            n.set_cursor_position(end, window, cx);
        });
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
        let words = note.read(cx).value().trim().to_string();
        let mut text = words.clone();
        if let Some(task) = self.world.tasks.get(&id).filter(|_| !self.note_answers) {
            text = self.whole_note(task, &text);
        }
        if text.is_empty() {
            return;
        }
        self.note = None;
        if self.note_answers {
            self.reply(id, text, window, cx);
            // It did not arrive, so it waits for the next try.
            if self.problem.is_some() {
                self.drafts.insert(Draft::Note(id, true), words);
            }
            self.keep_words(cx);
            return self.take_keys(window, cx);
        }
        let Some(agent) = self.world.tasks.get(&id).map(|t| t.agent_id) else {
            return;
        };
        self.problem = None;
        let told = self.is_demo() || self.tell(agent, text.clone(), cx);
        if !told && self.problem.is_none() {
            self.resume(self.lead_of(agent), Some(text), window, cx);
        }
        // It is with the agent again, so it leaves the queue until it comes back.
        if self.problem.is_some() {
            self.drafts.insert(Draft::Note(id, false), words);
        } else {
            self.remarks.remove(&id);
            if told {
                self.leave(Outcome::SentBack, cx);
                self.did(Undo::Sent(agent));
            } else {
                self.mark_reviewed(id, Outcome::SentBack);
                self.task = None;
                self.claim = 0;
            }
        }
        self.keep_words(cx);
        self.take_keys(window, cx);
        cx.notify();
    }

    pub fn composer(&self, answerable: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let comments = self.task.filter(|_| !self.note_answers).and_then(|id| {
            let n = self.remarks.get(&id).map_or(0, Vec::len);
            (n > 0).then_some((id, n))
        });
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
            .children(comments.map(|(id, n)| {
                div()
                    .child(div().text_size(px(12.)).text_color(p.muted).child(format!(
                        "And {} on the change",
                        count(n, "comment", "comments")
                    )))
                    .child(self.remark_rows(id, "note", cx))
            }))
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

    pub fn open_how(&mut self, cx: &mut Context<Self>) {
        self.leave_sheet(cx);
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
        self.share_blocks();
        if !self.is_demo() {
            self.settings.save(&self.data);
        }
        cx.notify();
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
                effort,
                leader,
                own_copy,
                phone,
                chrome,
                inside,
                empty,
                task,
                when,
                day,
                hour,
                ..
            } => {
                let how = (*model, *effort, *own_copy, (*phone, *chrome));
                let who = (*leader, task, *empty);
                let when = (*when, *day, hour);
                let new = self.draw_new(name, (folder.as_ref(), inside), how, who, when, cx);
                (540., new.into_any_element())
            }
            Overlay::Settings(prefs) => (900., self.draw_settings(prefs, cx).into_any_element()),
            Overlay::Commit(commit) => (560., self.draw_commit(commit, cx).into_any_element()),
            Overlay::Back(back) => (560., self.draw_back(back, cx).into_any_element()),
            Overlay::How => (640., self.draw_how(cx).into_any_element()),
            Overlay::Usage => (440., self.draw_usage(cx).into_any_element()),
            Overlay::Leaving => (460., self.draw_leaving(cx).into_any_element()),
            Overlay::Rename { name, .. } => (420., self.draw_rename(name, cx).into_any_element()),
        };
        // Above what was pressed to open it.
        let corner = matches!(overlay, Overlay::Usage);
        Some(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .when(corner, |d| d.items_end().justify_end())
                .when(!corner, |d| d.items_center())
                // The longest one needs the room.
                .pt(px(
                    if matches!(overlay, Overlay::Settings(_) | Overlay::New { .. }) {
                        48.
                    } else {
                        96.
                    },
                ))
                .pb(px(if corner { 36. } else { 20. }))
                .px(px(14.))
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
                        .max_w_full()
                        .max_h_full()
                        .min_h_0()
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
        let total = items.len();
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
                                        "outdated" | "unproven" => p.doubt(),
                                        "question" if !item.detail.is_empty() => p.warn,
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
                    ))
                    .when(total > first + 10, |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(format!(
                                    "{} more. Write to narrow it down.",
                                    total - first - 10
                                )),
                        )
                    }),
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
            .px(px(11.))
            .py(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(if on { p.text } else { p.line })
            .cursor_pointer()
            .when(on, |d| d.bg(select))
            .when(!on, |d| d.text_color(muted).hover(move |s| s.bg(hover)))
            .child(label.to_string())
    }

    /// The mouse leaves the keyboard on what it pressed, and there Enter would not start.
    fn back_to_name(&self, e: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::New { name, .. }) = &self.overlay
            && !e.is_keyboard()
        {
            name.update(cx, |n, cx| n.focus(window, cx));
        }
    }

    /// The choices of a new session, one of them taken.
    fn chips_of(
        &self,
        name: &'static str,
        names: &[&'static str],
        at: usize,
        cx: &mut Context<Self>,
        set: fn(&mut Overlay, usize),
    ) -> Div {
        let p = palette(cx);
        div()
            .flex()
            .gap(px(6.))
            .children(names.iter().enumerate().map(|(i, label)| {
                in_sight(
                    Self::chip((name, i), label, i == at, &p).on_click(cx.listener(
                        move |this, e, window, cx| {
                            if let Some(new) = &mut this.overlay {
                                set(new, i);
                            }
                            this.back_to_name(e, window, cx);
                            cx.notify();
                        },
                    )),
                )
            }))
    }

    /// Who can lead here, by the name people know.
    pub fn leaders(&self) -> Vec<(&'static str, &'static str)> {
        let here = programs::all().filter(|p| self.installed.contains(&p.id()));
        let here = here.map(|p| (p.name(), p.id()));
        here.chain([("Local model", LOCAL)]).collect()
    }

    /// Those that Alibi knows and this computer does not have.
    fn draw_absent(&self, p: &Palette) -> Option<Div> {
        let gone = programs::all().filter(|p| !self.installed.contains(&p.id()));
        let gone: Vec<&str> = gone.map(|p| p.name()).collect();
        let said = format!("Not on this computer: {}", gone.join(", "));
        let small = div().mt(px(4.)).text_size(px(12.)).text_color(p.muted);
        (!gone.is_empty()).then(|| small.child(said))
    }

    /// A program that only tells what it does through files in its own folder.
    fn draw_piece(
        &self,
        program: &'static dyn Program,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let piece = program.piece().filter(|piece| !piece.is_there())?;
        let folder = piece.paths().next()?.parent()?.display().to_string();
        let taken = if piece.registers() {
            format!(
                " and adds them to {} as an extension that can run commands",
                program.name()
            )
        } else {
            String::new()
        };
        let said = format!(
            "Alibi only shows its terminal until you connect it: no blocks, no usage and nothing to \
             review. To connect it, Alibi writes two files in {folder}{taken}. {}",
            program.costs()
        );
        let label = if self.connecting {
            "Connecting".to_string()
        } else {
            format!("Connect {}", program.name())
        };
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(9.))
                .mt(px(10.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.line)
                .child(said)
                .child(
                    button("connect", "plus", &label, "", true, p).on_click(cx.listener(
                        move |this, e, window, cx| {
                            this.connect(program, cx);
                            this.back_to_name(e, window, cx);
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    fn draw_new(
        &self,
        name: &Entity<InputState>,
        (folder, inside): (Option<&PathBuf>, &[PathBuf]),
        (model, effort, own_copy, (phone, chrome)): (usize, usize, bool, (bool, bool)),
        (leader, task, empty): (&'static str, &Entity<TextareaState>, bool),
        (when, day, hour): (usize, usize, &Entity<InputState>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let program = programs::of(leader);
        let models = program.map_or(&[][..], |p| p.models());
        let efforts = program.map_or(&[][..], |p| p.efforts());
        // Only those with a terminal begin by themselves.
        let when = if program.is_some() { when } else { 0 };
        let wrong = when > 0 && read_time(&hour.read(cx).value()).is_none();
        let label = |text: &str| {
            div()
                .mt(px(18.))
                .mb(px(7.))
                .text_size(px(12.))
                .text_color(p.muted)
                .child(text.to_string())
        };
        // The terminal asks for it by itself, unless it is written already.
        let prepared = !task.read(cx).value().trim().is_empty();
        let in_use = folder.as_ref().is_some_and(|f| {
            let mut agents = self.world.agents.values();
            agents.any(|a| a.state.is_live() && Path::new(&a.cwd) == f.as_path())
        });
        let option = |control: Stateful<Div>, name: &'static str, about: &'static str| {
            let about = div().text_size(px(12.)).text_color(p.muted).child(about);
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .mt(px(18.))
                .child(in_sight(control))
                .child(div().flex_1().min_w_0().child(name).child(about))
        };
        let git = folder.is_none_or(|f| in_git(f));
        let ready = folder.is_some();
        let form = div()
            .id("new-form")
            .flex_1()
            .min_h_0()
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
                    .flex_wrap()
                    .children(self.leaders().into_iter().enumerate().map(|(i, (name, id))| {
                        Self::chip(("leader", i), name, id == leader, &p).on_click(cx.listener(
                            move |this, e, window, cx| {
                                this.lead_with(id);
                                this.back_to_name(e, window, cx);
                                cx.notify();
                            },
                        ))
                    })),
            )
            .child(
                div()
                    .mt(px(7.))
                    .text_color(p.muted)
                    .child(program.map_or(ABOUT_LOCAL, |p| p.about())),
            )
            .children(program.and_then(|program| self.limit_note(program, &p)))
            .children(program.and_then(|program| self.draw_piece(program, &p, cx)))
            .children(self.draw_absent(&p))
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
                            .on_click(cx.listener(move |this, e, window, cx| {
                                if let Some(Overlay::New { folder, inside, .. }) = &mut this.overlay {
                                    *folder = Some(f.clone());
                                    *inside = projects_in(&f);
                                }
                                this.back_to_name(e, window, cx);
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
            .when(!inside.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(10.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child("It works here, and git sees nothing of it. One of the projects inside?"),
                )
                .child(
                    div().flex().flex_wrap().gap(px(6.)).mt(px(7.)).children(
                        inside.iter().enumerate().map(|(i, f)| {
                            let f = f.clone();
                            Self::chip(("inside", i), &folder_name(&f), false, &p).on_click(
                                cx.listener(move |this, e, window, cx| {
                                    if let Some(Overlay::New { folder, inside, .. }) =
                                        &mut this.overlay
                                    {
                                        *folder = Some(f.clone());
                                        inside.clear();
                                    }
                                    this.back_to_name(e, window, cx);
                                    cx.notify();
                                }),
                            )
                        }),
                    ),
                )
            })
            .child(label("Name"))
            .child(Input::new(name))
            .when(program.is_some(), |d| {
                d.child(label("When"))
                    .child(self.chips_of("when", &TIMES, when, cx, |new, i| {
                        if let Overlay::New { when, .. } = new {
                            *when = i;
                        }
                    }))
                    .when(when == 4, |d| {
                        let days = self.chips_of("day", &DAYS, day, cx, |new, i| {
                            if let Overlay::New { day, .. } = new {
                                *day = i;
                            }
                        });
                        d.child(days.mt(px(7.)))
                    })
                    .when(when > 0, |d| {
                        let about = match (wrong, when) {
                            (true, _) => "Write it like 09:00",
                            (_, 1) => "Only the minutes count",
                            _ => "In the time of this computer, while Alibi is open",
                        };
                        let color = if wrong { p.text } else { p.muted };
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .mt(px(9.))
                                .child(div().w(px(90.)).child(Input::new(hour)))
                                .child(div().text_size(px(12.)).text_color(color).child(about)),
                        )
                    })
            })
            .when(program.is_none() || when > 0 || prepared, |d| {
                d.child(label("What should it do?"))
                    .child(Textarea::new(task))
                    .when(empty, |d| {
                        d.child(
                            div()
                                .mt(px(6.))
                                .text_size(px(12.))
                                .text_color(p.text)
                                .child("It starts as soon as it knows what to do. Write it here."),
                        )
                    })
            })
            .when(!models.is_empty(), |d| {
                let names = models.iter().map(|(name, _)| *name).collect::<Vec<_>>();
                d.child(label("Model")).child(self.chips_of(
                    "model",
                    &names,
                    model,
                    cx,
                    |new, i| {
                        if let Overlay::New { model, .. } = new {
                            *model = i;
                        }
                    },
                ))
            })
            .when(!efforts.is_empty(), |d| {
                let names = efforts.iter().map(|(name, _)| *name).collect::<Vec<_>>();
                d.child(label("Effort")).child(self.chips_of(
                    "effort",
                    &names,
                    effort,
                    cx,
                    |new, i| {
                        if let Overlay::New { effort, .. } = new {
                            *effort = i;
                        }
                    },
                ))
            })
            .child(option(
                if git {
                    let own = switch("own-copy", "Its own copy of the project", own_copy, &p);
                    own.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Overlay::New { own_copy, .. }) = &mut this.overlay {
                            *own_copy ^= true;
                        }
                        cx.notify();
                    }))
                } else {
                    div().id("no-copy").child(icon("ring", 16., p.muted))
                },
                "Its own copy of the project",
                match git {
                    true if !own_copy && in_use => {
                        "An agent works in this folder now. Without a copy, their changes mix"
                    }
                    true => "On its own branch, so it never mixes with other sessions",
                    false => "Not here: git does not follow this folder, so there is nothing to copy",
                },
            ))
            .when_some(program.and_then(|p| p.phone()), |d, about| {
                let phone = switch("phone", "On your phone too", phone, &p);
                let phone = phone.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(Overlay::New { phone, .. }) = &mut this.overlay {
                        *phone ^= true;
                    }
                    cx.notify();
                }));
                d.child(option(
                    phone,
                    "On your phone too",
                    about,
                ))
            })
            .when_some(program.and_then(|p| p.chrome()).filter(|_| when == 0), |d, about| {
                let chrome = switch("chrome", "With your own Chrome", chrome, &p);
                let chrome = chrome.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(Overlay::New { chrome, .. }) = &mut this.overlay {
                        *chrome ^= true;
                    }
                    cx.notify();
                }));
                d.child(option(
                    chrome,
                    "With your own Chrome",
                    about,
                ))
            });
        // Always in sight, however short the window is.
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(form.overflow_y_scrollbar())
                    // It fades where it goes on.
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(16.))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(p.ground.opacity(0.), 0.),
                                linear_color_stop(p.ground, 1.),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(24.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(p.line)
                    .items_center()
                    .when(!ready, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(p.muted)
                                .child("Choose a folder first"),
                        )
                    })
                    .when(ready && empty, |d| {
                        let why = "Write what it should do first";
                        d.child(div().flex_1().min_w_0().child(why))
                    })
                    .child(button("no", "close", "Cancel", "Esc", false, &p).on_click(
                        cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                    ))
                    .child(
                        match when {
                            0 => button("start", "terminal", "Start session", "Enter", ready, &p),
                            _ => button("start", "again", "Schedule it", "Enter", ready, &p),
                        }
                        .when(!ready, |b| b.opacity(0.5))
                        // Without a folder it asks for one.
                        .on_click(cx.listener(|this, _, window, cx| this.start_new(window, cx))),
                    ),
            )
    }

    /// For what goes wrong by itself, while something else may still be waiting to be read.
    pub fn tell_also(&mut self, text: String) {
        self.problem = Some(match self.problem.take() {
            Some(before) if before.contains(&text) => before,
            Some(before) => format!("{}. {text}", before.trim_end_matches('.')),
            None => text,
        });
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
                .child(text)
                .into_any_element();
        }
        let names: Vec<&str> = programs::all().map(|p| p.name()).collect();
        let names = in_words(&names);
        let point = |name: &str, title: &str, text: &str| {
            div()
                .flex()
                .gap(px(14.))
                .child(div().pt(px(2.)).child(icon(name, 17., p.muted)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(title.to_string()),
                        )
                        .child(div().text_color(p.muted).child(text.to_string())),
                )
        };
        div().id("welcome").flex().size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .m_auto()
                .py(px(20.))
                .gap(px(18.))
                .w_full()
                .max_w(px(460.))
                .px(px(16.))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::SEMIBOLD).text_size(px(30.)).line_height(relative(1.15)).child("Your agents say it works.").child(div().child("See the proof.")))
                .child(point("terminal", "Work as you always do", &format!("{names} open here in their own terminals, with your accounts and settings.")))
                .child(point("proven", "Every claim gets checked", "Tests, builds and changes are recorded as they happen. If the code changes later, the proof expires."))
                .child(point("server", "Your history stays on this computer", "No account and no cloud of ours. You can delete it whenever you want."))
                .child(div().flex().mt(px(8.)).child(
                    button("first", "plus", "Open a project", &hint("new"), true, &p).h(px(40.)).on_click(cx.listener(|this, _, window, cx| this.new_session(window, cx))),
                ).child(
                    button("how", "question", "How it works", "", false, &p).h(px(40.)).on_click(cx.listener(|this, _, _, cx| this.open_how(cx))),
                ).gap(px(8.)))
                .children(self.elsewhere(cx)),
        ).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_folder_of_projects_offers_them() {
        let top = std::env::temp_dir().join(format!("alibi-projects-{}", std::process::id()));
        let make = |name: &str| std::fs::create_dir_all(top.join(name)).unwrap();
        ["shop/.git", "notes", "site/.git"]
            .into_iter()
            .for_each(make);
        let mut found = projects_in(&top);
        found.sort();
        let expected = [top.join("shop"), top.join("site")];
        let inside = projects_in(&top.join("shop"));
        std::fs::remove_dir_all(&top).unwrap();
        assert_eq!(found, expected);
        assert!(inside.is_empty(), "it is a project itself");
    }
}
