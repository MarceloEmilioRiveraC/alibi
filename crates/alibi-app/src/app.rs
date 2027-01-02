//! The window's state and what each command does to it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alibi_core::*;
use alibi_recorder::{Diff, Recorder};
use alibi_sim::Simulator;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::Options;
use crate::agents::Filter;
use crate::calls::Calls;
use crate::crew::Crew;
use crate::kept::Words;
use crate::live::{Found, Live, Missing, Start};
use crate::menu::{Menu, Undo};
use crate::motion::{Places, arrive, stamp, tap};
use crate::others::Others;
use crate::overlay::{Draft, Overlay};
use crate::parts::Parts;
use crate::player::Player;
use crate::prefs::Page;
use crate::proof::ChangedFile;
use crate::remarks::{Remark, Writing};
use crate::settings::Settings;
use crate::shelf::Shelf;
use crate::sidebar::WIDTHS;
use crate::theme::{BODY, palette, px};
use crate::timeline::Timeline;
use crate::trail::Trail;
use crate::tree::Now;
use crate::ui::cover;

actions!(
    alibi,
    [
        NextTask,
        PreviousTask,
        NextClaim,
        PreviousClaim,
        Accept,
        SendBack,
        CheckAgain,
        Comment,
        FileRead,
        GoBack,
        Before,
        After,
        GoForward,
        ShowWork,
        ShowReview,
        ShowAgents,
        ShowTimeline,
        NextTheme,
        ToggleSide,
        Find,
        NewSession,
        OpenSettings,
        Cancel,
        FoundNext,
        FoundPrevious,
        NextWaiting,
        NextControl,
        PreviousControl,
        TakeBack,
        Leave,
        ShowKeys
    ]
);

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    Work,
    Review,
    Agents,
    Timeline,
    /// Only while a page is open.
    Browser,
}

impl View {
    pub const ALL: [View; 4] = [View::Work, View::Review, View::Agents, View::Timeline];

    pub fn label(self) -> &'static str {
        match self {
            View::Work => "Work",
            View::Review => "Review",
            View::Agents => "Agents",
            View::Timeline => "Timeline",
            View::Browser => "Browser",
        }
    }

    pub fn named(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|v| v.label().eq_ignore_ascii_case(name))
            .unwrap_or(View::Work)
    }
}

pub struct Alibi {
    pub world: World,
    pub view: View,
    /// The session whose work is open. `None` shows all of them.
    pub work: Option<Id>,
    pub trail: Trail,
    pub task: Option<Id>,
    /// Position in the list of claims of the open task.
    pub claim: usize,
    pub focus: FocusHandle,
    pub now: Millis,
    /// Which of the times it was checked is on show, the newest being 0.
    pub run: usize,
    pub settings: Settings,
    pub data: PathBuf,
    pub recorder: Option<Recorder>,
    /// The saved history has arrived.
    pub ready: bool,
    pub live: HashMap<Id, Live>,
    /// Added to every launch, from Alibi's own command line.
    pub extra: Vec<String>,
    /// The programs on this computer. Looked for when somebody is about to choose one.
    pub installed: Vec<&'static str>,
    /// The session whose terminal is open.
    pub terminal: Option<Id>,
    /// The view and terminal that last took the keyboard.
    pub keys_for: (View, Option<Id>),
    opening: Option<Start>,
    pub missing: Arc<Mutex<Missing>>,
    pub ports: (mpsc::Sender<Vec<Found>>, mpsc::Receiver<Vec<Found>>),
    pub blobs: Shelf,
    /// The pictures of the open proof, whole.
    pub pictures: HashMap<String, Arc<Image>>,
    /// The small ones beside each finished session. Without a picture while it is made.
    pub small: HashMap<String, Option<Arc<RenderImage>>>,
    pub lines: HashMap<String, Rc<[crate::proof::Line]>>,
    /// How many characters fit in a line of a proof.
    pub page_wide: usize,
    pub diffs: HashMap<Id, Rc<Diff>>,
    /// Outputs and changes already asked for.
    pub asked: HashSet<String>,
    pub rerunning: HashSet<Id>,
    /// The recording on show.
    pub player: Option<Player>,
    pub overlay: Option<Overlay>,
    pub menu: Option<Menu>,
    pub undo: Option<(Undo, Millis)>,
    /// The filter of the list of sessions, while it is open.
    pub looking_for: Option<(Entity<InputState>, Subscription)>,
    /// Who was answered last with the key that goes through all who wait.
    pub answering: Option<Id>,
    /// How every agent stands, worked out once for each picture.
    pub now_all: Now,
    pub note: Option<Entity<TextareaState>>,
    /// The note answers the agent's question, and does not send its work back.
    pub note_answers: bool,
    /// What was closed before it was sent.
    pub drafts: HashMap<Draft, String>,
    /// What can be taken back, the last one at the end.
    pub done: Vec<Undo>,
    /// A New session sheet that was closed with something written in it.
    pub kept_new: Vec<Overlay>,
    /// The sheet of a session that is on its way, in case it does not arrive.
    pub starting: HashMap<Id, Overlay>,
    /// Whether one of them arrived since the words were last written down.
    pub moved: bool,
    /// Whether the user is typing in a terminal or a filter.
    pub typing: bool,
    /// Whether the history was read. Without it nobody knows which work still exists.
    pub loaded: bool,
    /// The name and the task of a sheet from the last time Alibi was open.
    pub kept_words: Vec<(String, String)>,
    /// What is written down of all that waits to be sent.
    pub words: Words,
    /// Whether the key of the last accept went up again.
    pub let_go: bool,
    /// The work whose changes were on the page.
    pub seen: HashSet<Id>,
    /// Since when the window is not the one in use.
    pub left_at: Option<Millis>,
    /// The list goes to the agent that was opened from somewhere else.
    pub show_agent: bool,
    /// Files of a change that they marked as read, by task and what the change says of them.
    pub read: HashSet<(Id, u64)>,
    /// Work that git is putting in a commit now.
    pub committing: HashSet<Id>,
    /// The files of the change that was open last.
    pub files: Option<(Rc<Diff>, Rc<[ChangedFile]>)>,
    /// Whether the window is small, and whether the sidebar is open in it all the same.
    pub tiny: bool,
    pub side_over: bool,
    /// What Alibi itself wrote in the note that is open.
    pub note_made: Option<String>,
    /// The line of the open change that the keyboard is on.
    pub line: Option<usize>,
    pub page_scroll: UniformListScrollHandle,
    /// What the user picked of the questions that are not sent yet, by request.
    pub picked: HashMap<u64, crate::asks::Picked>,
    /// When the last request was answered.
    pub replied_at: Millis,
    /// The requests that are drawn, and since when they are these.
    pub asks_drawn: (Vec<u64>, Millis),
    /// Those of the schedule that wait for their copy of the project.
    pub beginning: std::collections::BTreeSet<Id>,
    pub pulls: crate::pulls::Pulls,
    pub limits: crate::limits::Limits,
    pub outside: crate::elsewhere::Outside,
    pub web: Option<Entity<crate::web::Web>>,
    /// The button that answers what an agent asks.
    pub to_answer: FocusHandle,
    /// Answers that go in a moment, so there is time to change them, and since when.
    pub unsent: HashMap<Id, (String, Millis)>,
    /// Said about lines of a change, by task, until the work goes back.
    pub remarks: HashMap<Id, Vec<Remark>>,
    pub remarking: Option<Writing>,
    pub crew: Crew,
    pub places: Places,
    pub parts: Parts,
    /// The task that was just accepted, and the colour of its verdict.
    pub stamped: Option<Id>,
    /// Where it was in the list and how tall, so the rows below can close the gap.
    pub gap: Option<(usize, Pixels)>,
    /// Something the user is writing to a worker.
    pub letter: Option<(Id, Entity<TextareaState>)>,
    pub problem: Option<String>,
    /// A program is being told how to speak to Alibi.
    pub connecting: bool,
    /// Agents of other programs that come to look or to ask.
    pub others: Others,
    /// The picture behind the window and where it came from.
    pub backdrop: Option<(PathBuf, Arc<RenderImage>)>,
    pub calls: Calls,
    /// The edge that the user is pulling.
    edge: Option<Edge>,
    demo: Option<Simulator>,
    pub agent: Option<Id>,
    pub filter: Filter,
    /// Agents in the order they are drawn, with their depth.
    pub rows: Vec<(Id, usize)>,
    pub agents_scroll: UniformListScrollHandle,
    pub timeline: Timeline,
    /// Minutes to add to UTC for the user's clock.
    pub zone_min: i64,
}

impl Alibi {
    pub fn new(options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut world = World::default();
        let sim = (options.demo > 0).then(|| {
            let mut sim = Simulator::new(7);
            sim.history(options.demo, now())
                .into_iter()
                .for_each(|c| world.apply(c));
            sim
        });
        let settings = options.settings.clone();
        let recorder = sim.is_none().then(|| {
            let oldest = now() - Millis::from(settings.keep_days) * 86_400_000;
            Recorder::start(options.data.clone(), oldest)
        });
        let task = world.review_queue().get(options.task).map(|(t, _)| t.id);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut turn = 0u32;
            let mut heard = false;
            let mut quick = true;
            // What arrived and is not on the screen yet, and when the last of it was drawn.
            let (mut unseen, mut seen) = (false, 0);
            loop {
                // Short turns while something can arrive at any moment, longer ones to rest.
                let turns = if quick { 1 } else { REST };
                cx.background_executor().timer(TURN * turns).await;
                turn += turns;
                let every = |n: u32| turn / n != (turn - turns) / n;
                let alive = this.update_in(cx, |this, window, cx| {
                    quick = this.is_busy();
                    let news = this.listen() | this.answer_door(cx) | this.hear_elsewhere();
                    heard |= news;
                    this.hear_tray(window, cx);
                    this.rest_web(cx);
                    unseen |= news;
                    // The first news shows at once. A stream of them, a few times a second.
                    if unseen && turn - seen >= CALM {
                        (unseen, seen) = (false, turn);
                        cx.notify();
                    }
                    if let Some(start) = this.opening.take_if(|_| this.ready) {
                        this.start_session(start, window, cx);
                    }
                    if every(400) || turn == turns {
                        this.look_elsewhere(window);
                    }
                    if every(200) {
                        this.keep_time(window, cx);
                    }
                    if every(1200) {
                        this.look_at_all();
                    }
                    if every(60) {
                        this.look_for_servers();
                        this.look_at_pulls();
                        this.look_at_limits();
                        this.look_at_open_task();
                    }
                    if !every(5) {
                        return;
                    }
                    if std::mem::take(&mut this.moved) {
                        this.keep_words(cx);
                    }
                    let before = std::mem::replace(&mut this.now, now());
                    this.timeline.advance(this.now - before, this.now);
                    let changes = this
                        .demo
                        .as_mut()
                        .map(|s| s.tick(now()))
                        .unwrap_or_default();
                    let moved = !changes.is_empty();
                    this.apply(changes);
                    if this.ready && (std::mem::take(&mut heard) || !this.others.counts()) {
                        this.count_news();
                    }
                    if this.ready {
                        this.call_user(window);
                    }
                    this.deliver(cx);
                    // With nothing new, a frame now and then keeps "12 s ago" honest.
                    if moved || this.timeline.playing || every(if quick { 20 } else { 100 }) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (others, shut) = Others::load(&options.data, options.demo > 0);
        let words = match options.demo {
            0 => Words::load(&options.data),
            _ => Words::default(),
        };
        let mut this = Self {
            run: 0,
            calls: Calls::new(options.tray, options.quiet),
            edge: None,
            settings,
            data: options.data.clone(),
            recorder,
            ready: false,
            live: HashMap::new(),
            extra: options.extra.clone(),
            installed: Vec::new(),
            terminal: None,
            keys_for: (options.view, None),
            opening: None,
            missing: Arc::default(),
            ports: mpsc::channel(),
            blobs: Shelf::new(MOST_BLOBS),
            pictures: HashMap::new(),
            small: HashMap::new(),
            lines: HashMap::new(),
            page_wide: 0,
            diffs: HashMap::new(),
            asked: HashSet::new(),
            rerunning: HashSet::new(),
            player: None,
            overlay: None,
            menu: None,
            undo: None,
            looking_for: None,
            answering: None,
            now_all: Now::default(),
            note: None,
            note_answers: false,
            drafts: words.drafts.iter().cloned().collect(),
            done: Vec::new(),
            kept_new: Vec::new(),
            starting: HashMap::new(),
            moved: false,
            typing: false,
            loaded: false,
            kept_words: words.new.clone(),
            let_go: true,
            seen: HashSet::new(),
            left_at: None,
            show_agent: false,
            read: HashSet::new(),
            committing: HashSet::new(),
            files: None,
            tiny: false,
            side_over: false,
            note_made: None,
            line: None,
            page_scroll: UniformListScrollHandle::new(),
            to_answer: cx.focus_handle(),
            picked: HashMap::new(),
            pulls: Default::default(),
            limits: Default::default(),
            outside: Default::default(),
            web: None,
            replied_at: 0,
            asks_drawn: Default::default(),
            beginning: Default::default(),
            unsent: HashMap::new(),
            remarks: words.remarks.iter().cloned().collect(),
            words,
            remarking: None,
            crew: Crew::default(),
            places: Places::default(),
            parts: Parts::new(cx),
            stamped: None,
            gap: None,
            letter: None,
            problem: options.problem.clone().or(shut),
            connecting: false,
            others,
            backdrop: None,
            work: options
                .work
                .checked_sub(1)
                .and_then(|n| world.children(None).nth(n))
                .map(|a| a.id),
            trail: Trail::default(),
            world,
            view: options.view,
            task,
            claim: options.claim,
            focus,
            now: now(),
            demo: sim,
            agent: None,
            filter: Filter::All,
            rows: Vec::new(),
            agents_scroll: UniformListScrollHandle::new(),
            timeline: Timeline::default(),
            zone_min: zone_minutes(),
        };
        this.look_for_programs();
        if let Some(folder) = options.open.clone() {
            let start = Start {
                folder,
                program: this.usual_program(),
                name: String::new(),
                model: options.model.clone(),
                prompt: options.prompt.clone(),
                phone: false,
                chrome: false,
                effort: String::new(),
                again: None,
            };
            // Once the history is here, so that the folder keeps its project.
            this.opening = Some(start);
        }
        if options.demo > 0 {
            this.settings.blocks = crate::lessons::made_up();
        }
        this.share_blocks();
        this.set_behind(window, cx);
        if options.demo > 0 {
            // To show what coming back looks like.
            this.timeline.away = Some(now() - 4 * 60_000);
        }
        // Back from an editor, a look may have changed.
        cx.observe_window_activation(window, |this, window, cx| {
            // A moment in another window is not being away.
            let since = |at: &Millis| now() - *at > 3 * 60_000;
            if !window.is_window_active() {
                this.left_at.get_or_insert_with(now);
            } else if let Some(at) = this.left_at.take().filter(since) {
                this.timeline.away = Some(at);
            }
            if window.is_window_active() {
                // Also when another Alibi, started again, brought this one back.
                this.calls.hidden = false;
                if !this.is_demo() {
                    this.look_at_looks(cx);
                }
            }
        })
        .detach();
        // What had the keyboard may leave the window, and then no shortcut would get anywhere.
        cx.on_focus_lost(window, |this, window, cx| this.take_keys(window, cx))
            .detach();
        match options.sheet.as_str() {
            "find" => this.find_or_run(window, cx),
            "how" => this.open_how(cx),
            "back" => this.write_back(window, cx),
            "new" => this.new_session(window, cx),
            sheet => {
                if let Some(page) = Page::named(sheet) {
                    this.open_settings(page, window, cx);
                }
            }
        }
        this
    }

    pub fn is_demo(&self) -> bool {
        self.demo.is_some()
    }

    /// The user may edit files too, so the open task is checked against the folder now and then.
    fn look_at_open_task(&self) {
        let agent = self
            .task
            .and_then(|t| self.world.tasks.get(&t))
            .and_then(|t| self.world.agents.get(&t.agent_id));
        if let (Some(recorder), Some(agent)) = (&self.recorder, agent) {
            recorder.look(&agent.cwd);
        }
    }

    pub fn pick_claim(&mut self, index: usize, cx: &mut Context<Self>) {
        self.claim = index;
        self.run = 0;
        self.line = None;
        // Whoever presses a claim wants to see its proof.
        if !self.settings.proof_shown {
            self.change(|s| s.proof_shown = true, cx);
        }
        cx.notify();
    }

    fn is_filtering(&self, window: &Window, cx: &App) -> bool {
        let field = self.looking_for.as_ref();
        field.is_some_and(|(i, _)| i.focus_handle(cx).is_focused(window))
    }

    /// Whether what is pressed goes to a program, and is not a shortcut.
    fn is_typing(&self, window: &Window, cx: &App) -> bool {
        // Every letter is for the page or for its address.
        if self.view == View::Browser {
            return true;
        }
        let terminal = self.terminal.filter(|_| self.view == View::Agents);
        let terminal = terminal.and_then(|id| self.live.get(&id));
        terminal.is_some_and(|l| l.terminal.read(cx).focus.is_focused(window))
    }

    /// Paths as seen from their project, which is how people name them.
    pub fn short_path(&self, text: &str) -> String {
        let mut text = text.to_string();
        // A worker's own copy of the project.
        let copies = format!("{}\\", self.data.join("worktrees").display());
        for base in [copies.replace('\\', "/"), copies] {
            while let Some(at) = text.find(&base) {
                let rest = &text[at + base.len()..];
                let name = rest.find(['/', '\\']).map_or(rest.len(), |end| end + 1);
                text.replace_range(at..at + base.len() + name, "");
            }
        }
        for project in self.world.projects.values() {
            let slashes = project.path.replace('\\', "/");
            for base in [format!("{}\\", project.path), format!("{slashes}/")] {
                text = text.replace(&base, "");
            }
        }
        text
    }

    pub fn apply(&mut self, changes: Vec<Change>) {
        for change in changes {
            if let Change::Task(t) = &change {
                // Its files may have changed again.
                let key = format!("diff {}", t.id);
                self.asked.remove(&key);
                self.lines.remove(&key);
            }
            // The name the user gave stays, whatever its program calls it.
            let named = match change {
                Change::Agent(a) => Change::Agent(Agent {
                    name: match self.settings.arranged.names.get(&a.id) {
                        Some(name) => name.clone(),
                        None => a.name,
                    },
                    ..a
                }),
                other => other,
            };
            self.world.apply(named);
        }
    }

    pub fn open_task(&mut self, id: Id, cx: &mut Context<Self>) {
        self.put_aside(cx);
        self.task = Some(id);
        // Seeing it work says more than anything else, so that comes first.
        let filmed = |c: &Claim| {
            let shown = self.world.evidence(c.id).iter();
            shown.clone().any(|e| e.kind == EvidenceKind::Recording)
        };
        let claims = self.world.claims(id);
        self.claim = claims.iter().position(filmed).unwrap_or(0);
        self.run = 0;
        self.line = None;
        self.view = View::Review;
        cx.notify();
    }

    fn step_task(&mut self, by: isize, cx: &mut Context<Self>) {
        let queue: Vec<Id> = self
            .world
            .review_queue()
            .iter()
            .map(|(t, _)| t.id)
            .collect();
        if queue.is_empty() {
            return;
        }
        let at = queue.iter().position(|id| Some(*id) == self.task);
        let next = at.map_or(0, |i| {
            (i as isize + by).clamp(0, queue.len() as isize - 1) as usize
        });
        self.open_task(queue[next], cx);
    }

    /// Moves over the agents of the list, or of the timeline.
    fn step_agent(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.rows.iter().position(|(id, _)| Some(*id) == self.agent);
        let last = self.rows.len().saturating_sub(1) as isize;
        let next = at.map_or(0, |at| (at as isize + by).clamp(0, last) as usize);
        if let Some((id, _)) = self.rows.get(next) {
            self.agent = Some(*id);
            self.agents_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Up, down and their letters move over the list of the page.
    fn step(&mut self, by: isize, whole: bool, cx: &mut Context<Self>) {
        match self.view {
            View::Agents | View::Timeline => self.step_agent(by, cx),
            View::Review if !whole => self.step_claim(by, cx),
            _ if whole => self.step_task(by, cx),
            _ => {}
        }
    }

    fn step_claim(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.step_line(by) {
            return cx.notify();
        }
        let task = self.task.and_then(|t| self.world.tasks.get(&t));
        let total = task.map_or(0, |t| {
            self.world.claims(t.id).len() + usize::from(self.world.edited(t))
        });
        self.run = 0;
        self.claim = (self.claim as isize + by).clamp(0, total.saturating_sub(1) as isize) as usize;
        cx.notify();
    }

    /// How much the sidebar takes. A small window keeps its room for the page.
    pub fn side_width(&self, window: &Window) -> f32 {
        let shown = match is_small(window) {
            true => self.side_over,
            false => self.settings.side_shown,
        };
        if shown { self.settings.side } else { 0. }
    }

    pub fn toggle_side(&mut self, cx: &mut Context<Self>) {
        match self.tiny {
            true => self.side_over ^= true,
            false => self.change(|s| s.side_shown ^= true, cx),
        }
        cx.notify();
    }

    /// Accepts the open task, and says so with a stamp.
    pub fn stamp(&mut self, cx: &mut Context<Self>) {
        // Only what is on the page.
        if self.view != View::Review {
            return;
        }
        if self.task.is_some_and(|id| self.is_answering(id)) {
            return cx.notify();
        }
        let Some(task) = self.task.and_then(|id| self.world.tasks.get(&id)) else {
            return;
        };
        if task.accepted_at().is_some() {
            self.did(Undo::Said("You accepted this already.".into()));
            return cx.notify();
        }
        if let Some(why) = self.doubts(task).filter(|why| !self.is_sure(task.id, why)) {
            self.did(Undo::Sure(task.id, why));
            return cx.notify();
        }
        self.stamped = self.task;
        let queue = self.world.review_queue();
        let at = queue.iter().position(|(t, _)| Some(t.id) == self.task);
        self.gap = at.and_then(|at| Some((at, self.places.height("queue", at)?)));
        self.task
            .into_iter()
            .for_each(|id| self.did(Undo::Accepted(id)));
        self.accept(cx);
    }

    /// Whether an answer about this work is on its way, and says so.
    pub fn is_answering(&mut self, task: Id) -> bool {
        let is = self.unsent.contains_key(&task);
        if is {
            self.problem = Some("Your answer to it goes first. It is on its way.".into());
        }
        is
    }

    /// Why somebody might regret accepting this.
    fn doubts(&self, task: &alibi_core::Task) -> Option<String> {
        let said = self.remarks.get(&task.id).map_or(0, Vec::len) + self.half_said(task.id);
        if said > 0 {
            let comments = crate::ui::count(said, "comment", "comments");
            return Some(format!("You have {comments} that the agent has not read."));
        }
        if self.world.decision(task.agent_id).is_some() {
            return Some("It asks you something first.".into());
        }
        match self.world.verdict(task) {
            // A test that was changed can pass because of the change.
            Verdict::Proven => {
                let diff = self.diffs.get(&task.id)?;
                (!diff.rewritten_tests().is_empty() && !self.seen.contains(&task.id))
                    .then(|| "It rewrote a test, and you did not open that change.".into())
            }
            Verdict::Failed => Some("A check failed.".into()),
            Verdict::Outdated => Some("The code changed after it was checked.".into()),
            Verdict::Unproven => Some("Nothing shows that it works.".into()),
        }
    }

    /// Marks the open task as reviewed and moves to the next one.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        let task = self.task.and_then(|id| self.world.tasks.get(&id));
        if let Some(verdict) = task.map(|t| self.world.verdict(t)) {
            self.leave(verdict.into(), cx);
        }
    }

    /// The open task leaves the queue like that, and the next one opens.
    pub fn leave(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        let Some(id) = self.task else { return };
        let queue: Vec<Id> = self
            .world
            .review_queue()
            .iter()
            .map(|(t, _)| t.id)
            .collect();
        let at = queue.iter().position(|q| *q == id).unwrap_or(0);
        self.mark_reviewed(id, outcome);
        self.task = queue
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|i| queue.get(i)))
            .copied();
        self.claim = 0;
        cx.notify();
    }

    pub fn mark_reviewed(&mut self, id: Id, outcome: Outcome) {
        if let Some(mut task) = self.world.tasks.get(&id).cloned() {
            task.reviewed_at = Some(now());
            task.outcome = Some(outcome);
            self.record(vec![Change::Task(task)]);
        }
    }

    pub fn show(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.put_aside(cx);
        }
        self.view = view;
        cx.notify();
    }

    pub fn next_theme(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = crate::theme::names().collect();
        let at = names
            .iter()
            .position(|n| *n == palette(cx).name)
            .unwrap_or(0);
        self.set_theme(names[(at + 1) % names.len()], cx);
    }
}

/// What the user can make wider or narrower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Side,
    About,
    /// Between a finished work and its proof.
    Proof,
}

impl Alibi {
    /// The line between two parts of the window, to take hold of. Two presses put it back.
    pub fn edge(&self, edge: Edge, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let held = self.edge == Some(edge);
        let id = match edge {
            Edge::Side => "side-edge",
            Edge::About => "about-edge",
            Edge::Proof => "proof-edge",
        };
        div().flex_none().relative().w_0().child(
            div()
                .id(id)
                .absolute()
                .top_0()
                // The page is drawn over what is on its side.
                .left(px(-6.))
                .bottom_0()
                .w(px(8.))
                .occlude()
                .cursor_col_resize()
                .when(held, |d| d.bg(p.info))
                .hover(|s| s.bg(p.info.opacity(0.5)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if e.click_count > 1 {
                            this.edge = None;
                            let usual = Settings::default();
                            return this.change(
                                |s| match edge {
                                    Edge::Side => s.side = usual.side,
                                    Edge::About => s.about = usual.about,
                                    Edge::Proof => s.proof = usual.proof,
                                },
                                cx,
                            );
                        }
                        this.edge = Some(edge);
                        cx.notify();
                    }),
                ),
        )
    }

    fn pull_edge(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(edge) = self.edge else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        // In the units of the window, whatever size the user gave to everything.
        let unit = f32::from(px(1.));
        let (at, all) = (
            f32::from(e.position.x) / unit,
            f32::from(window.viewport_size().width) / unit,
        );
        let side = self.side_width(window);
        let s = &mut self.settings;
        match edge {
            Edge::Side => s.side = at.clamp(WIDTHS.0, WIDTHS.1.min(all * 0.45)),
            Edge::About => s.about = (all - at).clamp(300., (all * 0.5).max(300.)),
            Edge::Proof => {
                let page = all - side;
                s.proof = ((all - at) / page.max(1.)).clamp(0.25, 0.7);
            }
        }
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.edge.take().is_some() {
            self.change(|_| {}, cx);
        }
    }

    /// Whether something is open over the window.
    pub fn is_covered(&self) -> bool {
        self.overlay.is_some() || self.menu.is_some()
    }

    /// What the chosen tab shows.
    pub fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.view {
            View::Work => self.work_view(window, cx).into_any_element(),
            View::Review => self.review(window, cx).into_any_element(),
            View::Agents => self.agents_view(window, cx).into_any_element(),
            View::Timeline => self.timeline_view(window, cx).into_any_element(),
            View::Browser => match &self.web {
                Some(web) => web.clone().into_any_element(),
                None => div().into_any_element(),
            },
        }
    }
}

/// What is read from the history to be looked at does not take more than this.
const MOST_BLOBS: usize = 32 << 20;
/// How often the window looks for what arrived.
const TURN: Duration = Duration::from_millis(50);
/// Turns between two pictures of what keeps arriving.
const CALM: u32 = 4;
/// Turns in one, while nothing can arrive.
const REST: u32 = 5;

impl Render for Alibi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        self.follow();
        self.now_all = Now::of(&self.world);
        self.note_asks();
        cover(self.is_covered());
        let shown = (
            self.view,
            self.terminal.filter(|_| self.view == View::Agents),
        );
        let writing = self.note.is_some() || self.letter.is_some();
        if shown != self.keys_for && self.overlay.is_none() && !writing {
            self.take_keys(window, cx);
        }
        let context = match (&self.overlay, writing) {
            (Some(Overlay::Find { .. }), _) => "Alibi Open Finding",
            (Some(_), _) | (_, true) => "Alibi Open",
            _ if self.is_filtering(window, cx) => "Alibi Filtering",
            // A letter written in a comment is not a shortcut.
            _ if self.is_remarking(window, cx) => "Alibi Commenting",
            _ if self.menu.is_some() || self.is_typing(window, cx) => "Alibi",
            _ => "Alibi Browse",
        };
        let page = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(match self.view {
                View::Agents => self.agents_view(window, cx).into_any_element(),
                _ => self.parts.page(),
            });
        // A deeper page comes from the right, a tab from below.
        let (place, from) = match self.work.filter(|_| self.view == View::Work) {
            Some(id) => (ElementId::from(("page", id as u64)), point(px(22.), px(0.))),
            None => (self.view.label().into(), point(px(0.), px(14.))),
        };
        let body = arrive(page, place, 0, from);
        let (side, page) = self.veils(&p);
        let backdrop = self.draw_backdrop().filter(|_| side < 1.);
        let stamped = self.stamped.map(|id| stamp(id as u64, p.good, p.ground));
        self.tiny = is_small(window);
        self.typing = self.is_typing(window, cx) || self.is_filtering(window, cx);
        let contents = div()
            .relative()
            .key_context(context)
            .on_action(cx.listener(|this, _: &SendBack, window, cx| {
                tap("back", cx);
                this.write_back(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CheckAgain, _, cx| {
                tap("again", cx);
                this.check_again(cx);
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find_or_run(window, cx)))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                tap("new", cx);
                this.new_session(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextWaiting, window, cx| {
                this.next_waiting(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TakeBack, _, cx| this.take_back(cx)))
            .on_action(cx.listener(|_, _: &NextControl, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &PreviousControl, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|this, _: &Leave, window, cx| {
                this.looking_for = None;
                this.menu = None;
                this.line = None;
                this.take_keys(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(Page::Looks, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowKeys, window, cx| {
                this.open_settings(Page::Keys, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_overlay(window, cx)))
            .on_action(cx.listener(|this, _: &FoundNext, _, cx| {
                this.step_found(1, cx);
            }))
            .on_action(cx.listener(|this, _: &FoundPrevious, _, cx| {
                this.step_found(-1, cx);
            }))
            .track_focus(&self.focus)
            // On nothing in particular, Enter opens who is chosen in the list.
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let listed = matches!(this.view, View::Agents | View::Timeline);
                if e.keystroke.key == "enter"
                    && listed
                    && this.overlay.is_none()
                    && this.focus.is_focused(window)
                    && let Some(id) = this.agent
                {
                    this.open_agent(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTask, _, cx| this.step(1, true, cx)))
            .on_action(cx.listener(|this, _: &PreviousTask, _, cx| this.step(-1, true, cx)))
            .on_action(cx.listener(|this, _: &NextClaim, window, cx| {
                this.take_keys(window, cx);
                this.step(1, false, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousClaim, window, cx| {
                this.take_keys(window, cx);
                this.step(-1, false, cx)
            }))
            .on_action(cx.listener(|this, _: &Accept, _, cx| {
                // Holding the key down is one word, not many.
                if std::mem::take(&mut this.let_go) {
                    tap("accept", cx);
                    this.stamp(cx);
                }
            }))
            .on_key_up(cx.listener(|this, _: &KeyUpEvent, _, _| this.let_go = true))
            .on_action(cx.listener(|this, _: &FileRead, _, cx| this.read_here(cx)))
            .on_action(cx.listener(|this, _: &Comment, window, cx| {
                this.comment_here(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Before, _, cx| this.step_time(-1, cx)))
            .on_action(cx.listener(|this, _: &After, _, cx| this.step_time(1, cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go(-1, cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go(1, cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go(-1, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.go(1, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowWork, _, cx| this.open_tab(View::Work, cx)))
            .on_action(cx.listener(|this, _: &ShowReview, _, cx| this.show(View::Review, cx)))
            .on_action(cx.listener(|this, _: &ShowAgents, _, cx| this.show(View::Agents, cx)))
            .on_action(cx.listener(|this, _: &ShowTimeline, _, cx| this.show(View::Timeline, cx)))
            .on_action(cx.listener(|this, _: &NextTheme, _, cx| this.next_theme(cx)))
            .on_action(cx.listener(|this, _: &ToggleSide, _, cx| {
                this.toggle_side(cx);
            }))
            .when(self.edge.is_some(), |d| {
                d.cursor_col_resize()
                    .on_mouse_move(cx.listener(|this, e, window, cx| this.pull_edge(e, window, cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.let_go(cx)),
                    )
            })
            .flex()
            .flex_col()
            .size_full()
            .bg(p.side.opacity(side))
            .text_color(p.text)
            .font_family(BODY)
            .text_size(px(13.))
            .line_height(relative(1.45))
            .child(self.parts.title())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.side_width(window) > 0., |d| {
                        d.child(self.parts.side(self.settings.side))
                            .child(self.edge(Edge::Side, cx))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded_tl(px(10.))
                            .border_t_1()
                            .border_l_1()
                            .border_color(p.line)
                            .bg(p.ground.opacity(page))
                            .relative()
                            .child(self.parts.trail())
                            .child(div().flex().flex_1().min_h_0().child(body))
                            .children(stamped.map(|s| {
                                // Over the work, not over its proof.
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .h_full()
                                    .w(relative(if self.task.is_some() {
                                        1. - self.proof_part()
                                    } else {
                                        1.
                                    }))
                                    .child(s)
                            })),
                    ),
            )
            .children(self.status_bar(window, cx))
            .children(self.undo_bar(cx))
            .children({
                cover(false);
                self.overlay(cx)
            })
            // Over a sheet too: what went wrong there has to be seen there.
            .children(self.problem_bar(cx))
            .children(self.draw_menu(cx));
        div()
            .relative()
            .size_full()
            .children(backdrop)
            .child(contents)
    }
}

fn is_small(window: &Window) -> bool {
    window.viewport_size().width < px(1000.)
}

pub fn zone_minutes() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: the call only fills the struct it is given.
    let mode = unsafe { GetTimeZoneInformation(&mut zone) };
    let summer = if mode == 2 {
        zone.DaylightBias
    } else {
        zone.StandardBias
    };
    -((zone.Bias + summer) as i64)
}
