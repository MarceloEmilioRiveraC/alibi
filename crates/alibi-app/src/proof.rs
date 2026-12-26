//! The proof itself: the output, the change or the picture, without opening anything.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use alibi_core::{Task, *};
use alibi_recorder::file_in;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::motion::arrive;
use crate::remarks::spot_at;
use crate::syntax::{Ink, inks, language};
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    Quiet,
    Good,
    Bad,
    BadLine,
    Added,
    Removed,
    File,
    Gap,
}

pub struct Line {
    text: SharedString,
    tone: Tone,
    pub number: Option<u32>,
    /// The whole line, when only its beginning fits here.
    whole: Option<SharedString>,
    /// It goes on with the line above.
    goes_on: bool,
    /// A file that was read, so its lines are away.
    folded: bool,
    /// Whether it is code of a language that is known, and what its parts are.
    coloured: bool,
    inks: Vec<(Range<usize>, Ink)>,
}

impl Line {
    fn new(text: impl Into<SharedString>, tone: Tone, number: Option<u32>) -> Self {
        Self {
            text: text.into(),
            tone,
            number,
            whole: None,
            goes_on: false,
            folded: false,
            coloured: false,
            inks: Vec::new(),
        }
    }

    /// The file that starts here.
    pub fn file(&self) -> Option<&str> {
        (self.tone == Tone::File).then_some(&*self.text)
    }

    pub fn is_changed(&self) -> bool {
        !self.goes_on && matches!(self.tone, Tone::Added | Tone::Removed)
    }

    pub fn is_code(&self) -> bool {
        !self.goes_on && (self.number.is_some() || self.tone == Tone::Removed)
    }

    pub fn code(&self) -> &str {
        let all = self.whole.as_ref().unwrap_or(&self.text);
        all.get(1..).unwrap_or_default()
    }
}

/// Where the line starts that this one belongs to.
pub fn start_of(lines: &[Line], at: usize) -> usize {
    let mut at = at.min(lines.len().saturating_sub(1));
    while at > 0 && lines[at].goes_on {
        at -= 1;
    }
    at
}

/// A file of a change.
pub struct ChangedFile {
    pub name: String,
    added: usize,
    removed: usize,
    /// Another one as soon as the change says something else of it.
    mark: u64,
}

fn files_in(text: &str) -> Vec<ChangedFile> {
    let mut parts: Vec<(ChangedFile, DefaultHasher)> = Vec::new();
    let mut code = false;
    for line in text.lines() {
        if let Some(name) = file_in(line) {
            code = false;
            let name = name.to_string();
            let (added, removed, mark) = (0, 0, 0);
            let part = ChangedFile {
                name,
                added,
                removed,
                mark,
            };
            parts.push((part, DefaultHasher::new()));
        }
        let Some((part, hash)) = parts.last_mut() else {
            continue;
        };
        line.hash(hash);
        match line.as_bytes().first() {
            Some(b'@') => code = true,
            Some(b'+') if code => part.added += 1,
            Some(b'-') if code => part.removed += 1,
            _ => {}
        }
    }
    let done = parts.into_iter().map(|(mut part, hash)| {
        part.mark = hash.finish();
        part
    });
    done.collect()
}

/// What a press on a line of a page does.
type OnLine = Rc<dyn Fn(usize, &mut Window, &mut App)>;

impl Alibi {
    /// Asks for what the open claim needs, once. The demo has it all at hand.
    pub fn fetch(&mut self, task: &Task, picked: Option<&Evidence>) {
        // The size of the change shows on the left, so it is always asked for.
        if self.world.edited(task) && self.asked.insert(format!("diff {}", task.id)) {
            if self.is_demo() {
                let text = alibi_sim::diff(&task.title).to_string();
                let of = |c: char| {
                    text.lines()
                        .filter(|l| l.starts_with(c) && !l.starts_with(&format!("{c}{c}{c}")))
                        .count()
                };
                let diff = alibi_recorder::Diff {
                    files: text.matches("diff --git").count(),
                    added: of('+'),
                    removed: of('-'),
                    text,
                };
                self.diffs.insert(task.id, diff.into());
            } else if let (Some(recorder), Some(a)) =
                (&self.recorder, self.world.agents.get(&task.agent_id))
            {
                recorder.diff(a.id, task, &a.cwd);
            }
        }
        if let Some(key) = picked.and_then(|e| e.blob.as_ref()) {
            if !self.asked.insert(key.clone()) {
                return;
            }
            if let Some(bytes) = alibi_sim::blob(key).filter(|_| self.is_demo()) {
                self.keep_blob(key.clone(), bytes);
            } else if let Some(recorder) = &self.recorder {
                recorder.blob(key);
            }
        }
    }

    pub fn keep_blob(&mut self, key: String, bytes: Vec<u8>) {
        for gone in self.blobs.keep(key, bytes.into()) {
            // So it is read again the next time somebody looks.
            self.asked.remove(&gone);
            self.lines.remove(&gone);
        }
    }

    /// Has the pictures of this proof ready, and lets the ones of the last proof go.
    fn unwrap_pictures(&mut self, evidence: &[Evidence], cx: &mut Context<Self>) {
        let shown: Vec<&str> = evidence.iter().filter_map(|e| e.blob.as_deref()).collect();
        let old = |key: &String, _: &mut Arc<Image>| !shown.contains(&key.as_str());
        for (_, picture) in self.pictures.extract_if(old) {
            picture.remove_asset(cx);
        }
        for key in shown {
            if self.pictures.contains_key(key) {
                continue;
            }
            let Some(bytes) = self.blobs.get(key) else {
                continue;
            };
            let format = match bytes[..] {
                [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
                [0xff, 0xd8, ..] => ImageFormat::Jpeg,
                _ => continue,
            };
            let picture = Image::from_bytes(format, bytes.to_vec());
            self.pictures.insert(key.into(), picture.into());
        }
    }

    /// How many characters fit in a line of the page. The lines are cut again when it changes.
    fn fit(&mut self, narrow: bool, window: &Window) -> usize {
        let all = window.viewport_size().width - px(self.side_width(window));
        let wide = characters(if narrow { all } else { all * 0.48 }, window);
        if wide != self.page_wide {
            self.page_wide = wide;
            self.lines.clear();
            // It was a place in the lines of before.
            self.line = self.line.map(|_| usize::MAX);
        }
        wide
    }

    /// The text of a proof in lines, cut where the page ends, after `wide` characters.
    fn lines(&mut self, key: &str, diff: bool, wide: usize) -> Option<Rc<[Line]>> {
        if let Some(lines) = self.lines.get(key) {
            return Some(lines.clone());
        }
        let bytes = self.blobs.get(key)?;
        let text = without_escapes(&String::from_utf8_lossy(bytes));
        let lines: Rc<[Line]> = if diff {
            diff_lines(&text, wide)
        } else {
            let text: Vec<String> = text.lines().map(|l| squeeze(l, wide)).collect();
            let lines = output_lines(&text.join("\n")).into_iter();
            lines.flat_map(|line| wrap(line, wide)).collect()
        }
        .into();
        self.lines.insert(key.into(), lines.clone());
        Some(lines)
    }

    pub fn proof(
        &mut self,
        task: &Task,
        claim: Option<&Claim>,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let mut evidence: Vec<Evidence> = claim
            .map(|c| self.world.evidence(c.id).to_vec())
            .unwrap_or_default();
        evidence.sort_by_key(|e| std::cmp::Reverse((e.created_at, e.id)));
        let shots = evidence
            .iter()
            .filter(|e| e.kind == EvidenceKind::Screenshot)
            .count();
        self.run = self.run.min(evidence.len().saturating_sub(1));
        let picked = evidence.get(self.run).cloned();
        self.fetch(task, picked.as_ref());
        let content = match (&picked, claim) {
            (Some(e), _) if e.kind == EvidenceKind::Screenshot => {
                for e in &evidence {
                    self.fetch(task, Some(e));
                }
                self.unwrap_pictures(&evidence, cx);
                self.pictures(&evidence, shots, cx).into_any_element()
            }
            (Some(e), _) if e.kind == EvidenceKind::Recording => {
                self.recording(e, window, cx).into_any_element()
            }
            (Some(e), _) if e.kind != EvidenceKind::Note || e.blob.is_some() => {
                let wide = self.fit(narrow, window);
                self.exhibit(e, wide, cx).into_any_element()
            }
            (note, Some(_)) => self.no_proof(note.as_ref(), cx).into_any_element(),
            (_, None) if self.world.edited(task) => {
                let wide = self.fit(narrow, window);
                self.changes(task, (wide, narrow), cx).into_any_element()
            }
            _ => self.no_proof(None, cx).into_any_element(),
        };
        let old = picked.as_ref().zip(claim).filter(|(e, c)| {
            e.kind != EvidenceKind::Note
                && self.world.claim_verdict(task, c.id) == Verdict::Outdated
        });
        let old = old.map(|(e, _)| {
            let text = match self.changed_after(task, e.created_at) {
                Some((file, at)) => {
                    format!(
                        "An old result. The code changed after it: {file}, {}.",
                        ago(at, self.now)
                    )
                }
                None => "An old result. The code changed after it.".into(),
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .mx(px(14.))
                .mt(px(12.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(p.warn.opacity(0.13))
                .child(icon("outdated", 15., p.warn))
                .child(div().flex_1().min_w_0().child(text))
        });
        // Under the claims, reading a change needs the room more than they do.
        let tall = if claim.is_none() { 0.58 } else { 0.4 };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .bg(p.sheet)
            .border_color(p.line)
            .when(narrow, |d| d.w_full().h(relative(tall)).border_t_1())
            .when(!narrow, |d| d.w(relative(0.48)).h_full().border_l_1())
            .when(evidence.len() > 1 && shots == 0, |d| {
                d.child(self.runs(&evidence, cx))
            })
            .children(old)
            .child(div().flex_1().min_h_0().child(arrive(
                div().relative().size_full().child(content),
                SharedString::from(format!("proof {} {} {}", task.id, self.claim, self.run)),
                0,
                point(px(22.), px(0.)),
            )))
    }

    /// The last file somebody changed in the project after a check, and when.
    fn changed_after(&self, task: &Task, at: Millis) -> Option<(String, Millis)> {
        let project = self.world.agents.get(&task.agent_id)?.project_id;
        let here = self.world.agents.values();
        let here = here.filter(|a| a.project_id == project);
        let edits = here.flat_map(|a| {
            let after = self.world.events(a.id).iter().rev();
            after
                .take_while(|e| e.at > at)
                .filter(|e| e.kind == EventKind::Edit && e.path.is_some())
        });
        let last = edits.max_by_key(|e| e.at)?;
        Some((self.short_path(last.path.as_deref()?), last.at))
    }

    /// Every time it was checked, the newest first.
    fn runs(&self, evidence: &[Evidence], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let now = self.now;
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .px(px(12.))
            .pt(px(10.))
            .overflow_hidden()
            .children(evidence.iter().take(6).enumerate().map(|(i, e)| {
                let (name, color) = match (e.kind, e.passed) {
                    (EvidenceKind::Note, _) => ("unproven", p.muted),
                    (_, true) => ("seal", p.good),
                    (_, false) => ("failed", p.bad),
                };
                div()
                    .id(("run", i))
                    .named(format!("{}, {}", checked_by(e), ago(e.created_at, now)), &p)
                    .aria_selected(i == self.run)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .px(px(9.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .when(i == self.run, |d| d.bg(p.select))
                    .when(i != self.run, |d| {
                        d.text_color(p.muted).hover(|s| s.bg(p.hover))
                    })
                    .child(icon(name, 12., color))
                    .child(ago(e.created_at, now))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run = i;
                        cx.notify();
                    }))
            }))
    }

    pub fn heading(
        &self,
        icon_name: &str,
        title: String,
        detail: String,
        mono: bool,
        copy: Option<Arc<[u8]>>,
        p: &Palette,
    ) -> Div {
        let p = *p;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(10.))
            .child(icon(icon_name, 15., p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(mono, |d| d.font_family(MONO))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(detail),
            )
            .when_some(copy, |d, bytes| {
                d.child(
                    div()
                        .id("copy")
                        .named("Copy", &p)
                        .flex_none()
                        .px(px(7.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .hover(move |s| s.bg(p.hover).text_color(p.text))
                        .child("Copy")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                String::from_utf8_lossy(&bytes).into_owned(),
                            ));
                        }),
                )
            })
    }

    fn exhibit(
        &mut self,
        e: &Evidence,
        wide: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let title = if e.kind == EvidenceKind::Files {
            e.summary.clone()
        } else {
            e.subject.clone()
        };
        let mono = matches!(
            e.kind,
            EvidenceKind::Command | EvidenceKind::Server | EvidenceKind::Note
        );
        let bytes = e.blob.as_ref().and_then(|b| self.blobs.get(b)).cloned();
        let lines = e
            .blob
            .as_deref()
            .and_then(|b| self.lines(b, e.kind == EvidenceKind::Files, wide));
        let detail = format!("{}, {}", checked_by(e), ago(e.created_at, self.now));
        let empty = lines.as_ref().is_none_or(|l| l.is_empty());
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.heading(
                evidence_icon(e.kind),
                title,
                detail,
                mono,
                bytes.filter(|_| !empty),
                &p,
            ))
            .when(empty || e.kind == EvidenceKind::Note, |d| {
                d.child(
                    div()
                        .px(px(20.))
                        .pb(px(12.))
                        .text_size(px(15.))
                        .text_color(match (e.kind, e.passed) {
                            (EvidenceKind::Note, _) => p.text,
                            (_, true) => p.text,
                            (_, false) => p.bad,
                        })
                        .child(e.summary.clone()),
                )
            })
            .children(
                lines
                    .filter(|_| !empty)
                    .map(|l| page(l, Rc::default(), None, &p)),
            )
    }

    fn changes(
        &mut self,
        task: &Task,
        (wide, narrow): (usize, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let Some(diff) = self.diffs.get(&task.id).cloned() else {
            return div()
                .p(px(20.))
                .text_color(p.muted)
                .child("Reading the changes")
                .into_any_element();
        };
        debug_assert_eq!(wide, self.page_wide);
        let lines = self.lay_out(task.id).unwrap_or_default();
        let bytes: Arc<[u8]> = diff.text.as_bytes().into();
        let parts = self.files_of_change(task.id);
        let read = (parts
            .iter()
            .filter(|f| self.read.contains(&(task.id, f.mark))))
        .count();
        let detail = match read {
            0 => format!("{} added, {} removed", diff.added, diff.removed),
            n => format!("{n} of {} read", parts.len()),
        };
        let head = self.heading(
            "file",
            count(diff.files, "file changed", "files changed"),
            detail,
            false,
            Some(bytes),
            &p,
        );
        let body = if diff.files == 0 {
            div()
                .px(px(20.))
                .text_color(p.muted)
                .child("Alibi has no copy of these files. It skips large, ignored and secret ones, and changes that were undone.")
                .into_any_element()
        } else {
            let marks = self.remarked(task.id, &lines);
            let (me, id, by, all) = (cx.weak_entity(), task.id, task.agent_id, lines.clone());
            let press: OnLine = Rc::new(move |i, window, cx| {
                let i = start_of(&all, i);
                let _ = me.update(cx, |this, cx| {
                    if let Some(at) = spot_at(&all, i) {
                        // The keyboard goes on from the line that was clicked.
                        this.line = this.line.map(|_| i);
                        this.remark_on(id, at, window, cx);
                    } else if all[i].folded {
                        this.unfold(id, &all[i].text);
                        cx.notify();
                    } else if let Some(file) = all[i].file() {
                        this.open_in_editor(by, Some((file, None)), cx);
                    }
                });
            });
            self.land_on_line(&lines);
            let keys = Some((self.line, self.page_scroll.clone(), press));
            page(lines, marks, keys, &p).into_any_element()
        };
        // With one file there is nowhere to go, and a small page needs the room.
        let some_read = self.read.iter().any(|(of, _)| *of == task.id);
        let index = (diff.files > 1 && (!narrow || some_read)).then(|| self.index(task.id, cx));
        let under = (diff.files > 0).then(|| self.draw_remarks(task.id, cx));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(head)
            .children(index)
            .child(body)
            .children(under)
            .into_any_element()
    }

    /// The files of the change of a task, counted once.
    pub fn files_of_change(&mut self, task: Id) -> Rc<[ChangedFile]> {
        let Some(diff) = self.diffs.get(&task) else {
            return Rc::default();
        };
        if let Some((of, parts)) = &self.files
            && Rc::ptr_eq(of, diff)
        {
            return parts.clone();
        }
        let found: Rc<[ChangedFile]> = files_in(&diff.text).into();
        self.files = Some((diff.clone(), found.clone()));
        found
    }

    /// The lines of the change of a task as the page has them, without the files that were read.
    pub fn lay_out(&mut self, task: Id) -> Option<Rc<[Line]>> {
        let key = format!("diff {task}");
        if let Some(lines) = self.lines.get(&key) {
            return Some(lines.clone());
        }
        let diff = self.diffs.get(&task)?.clone();
        let mut lines = diff_lines(&diff.text, self.page_wide);
        if self.read.iter().any(|(of, _)| *of == task) {
            let files = self.files_of_change(task);
            let mut files = files.iter();
            let mut read = false;
            lines.retain_mut(|line| {
                if line.tone != Tone::File {
                    return !read;
                }
                read = files
                    .next()
                    .is_some_and(|f| self.read.contains(&(task, f.mark)));
                line.folded = read;
                true
            });
        }
        let lines: Rc<[Line]> = lines.into();
        self.lines.insert(key, lines.clone());
        Some(lines)
    }

    /// Shows the lines of a file again, if it was marked as read.
    pub fn unfold(&mut self, task: Id, file: &str) {
        let files = self.files_of_change(task);
        let mut gone = files.iter().filter(|f| f.name == file);
        if gone.any(|f| self.read.remove(&(task, f.mark))) {
            self.lines.remove(&format!("diff {task}"));
        }
    }

    /// Marks a file of the change as read, or takes that back.
    fn read_file(&mut self, task: Id, at: usize, cx: &mut Context<Self>) {
        let files = self.files_of_change(task);
        let Some(file) = files.get(at) else {
            return;
        };
        let read = self.read.insert((task, file.mark));
        if !read {
            self.read.remove(&(task, file.mark));
        }
        self.lines.remove(&format!("diff {task}"));
        // On to the next one that is not read, or to the one that opens again.
        let left = |i: &usize| !self.read.contains(&(task, files[*i].mark));
        let next = match read {
            true => (at + 1..files.len()).chain(0..at).find(left),
            false => Some(at),
        };
        let lines = self.lay_out(task).unwrap_or_default();
        let head = |i: usize| {
            lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.tone == Tone::File)
                .nth(i)
        };
        let head = next.and_then(head).map_or(0, |(i, _)| i);
        self.page_scroll.scroll_to_item(head, ScrollStrategy::Top);
        // The keyboard goes on from there too.
        let code = (head..lines.len()).find(|i| lines[*i].is_changed());
        self.line = self.line.and(code);
        cx.notify();
    }

    /// The same with the keyboard: the file of the line it is on, or the next one to read.
    pub fn read_here(&mut self, cx: &mut Context<Self>) {
        let task = self.task.and_then(|id| self.world.tasks.get(&id));
        let Some(task) = task.filter(|_| self.view == View::Review) else {
            return;
        };
        let (id, last) = (task.id, self.world.claims(task.id).len());
        if !self.world.edited(task) {
            return;
        }
        if self.claim != last {
            // First to where they are read.
            self.pick_claim(last, cx);
            return cx.notify();
        }
        let files = self.files_of_change(id);
        let here = self.line.zip(self.change_lines()).and_then(|(at, lines)| {
            let above = lines.get(..=at)?.iter();
            above
                .filter(|l| l.tone == Tone::File)
                .count()
                .checked_sub(1)
        });
        let next = || (0..files.len()).find(|i| !self.read.contains(&(id, files[*i].mark)));
        if let Some(at) = here.or_else(next) {
            self.read_file(id, at, cx);
        }
    }

    /// The files of a change. A press goes to the one, and the ring marks it as read.
    fn index(&mut self, task: Id, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let files = self.files_of_change(task);
        let tall = (files.len() as f32 * 24. + 8.).min(128.);
        let rows = files.iter().enumerate().map(|(i, file)| {
            let (name, added, removed) = (file.name.clone(), file.added, file.removed);
            let read = self.read.contains(&(task, file.mark));
            let row = div()
                .id(("to-file", i))
                .named(
                    format!("Go to {name}, {added} added, {removed} removed"),
                    &p,
                )
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .pr(px(20.))
                .h(px(24.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .when(read, |d| d.text_color(p.muted))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(div().text_color(p.good).child(format!("+{added}")))
                .child(div().text_color(p.bad).child(format!("\u{2212}{removed}")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let lines = this.lay_out(task).unwrap_or_default();
                    let mut heads = (0..lines.len()).filter(|i| lines[*i].tone == Tone::File);
                    if let Some(at) = heads.nth(i) {
                        this.page_scroll.scroll_to_item(at, ScrollStrategy::Top);
                    }
                    cx.notify();
                }));
            let state = if read { "read" } else { "not read yet" };
            let mark = div()
                .id(("read-file", i))
                .named(format!("{name}, {state}"), &p)
                .role(Role::CheckBox)
                .aria_toggled(read.into())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(24.))
                .ml(px(15.))
                .mr(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(match read {
                    true => icon("proven", 14., p.muted),
                    false => icon("ring", 14., p.muted),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.read_file(task, i, cx)));
            div()
                .flex()
                .flex_none()
                .child(in_sight(mark))
                .child(in_sight(row))
        });
        div()
            .flex_none()
            .h(px(tall))
            .pb(px(8.))
            .flex()
            .flex_col()
            .children(rows)
            .overflow_y_scrollbar()
    }

    fn pictures(
        &self,
        evidence: &[Evidence],
        shots: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let shown = evidence
            .iter()
            .filter(|e| e.kind == EvidenceKind::Screenshot)
            .take(2)
            .enumerate();
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(shown.map(|(i, e)| {
                let title = match (shots, i) {
                    (1, _) => e.subject.clone(),
                    (_, 0) => "After".into(),
                    _ => "Before".into(),
                };
                let detail = format!("{}, {}", checked_by(e), ago(e.created_at, self.now));
                let bytes = e.blob.as_ref().and_then(|b| self.pictures.get(b));
                div()
                    .child(self.heading("image", title, detail, false, None, &p))
                    .children(bytes.map(|picture| {
                        div().px(px(20.)).pb(px(10.)).child(
                            img(picture.clone())
                                .w_full()
                                .aspect_ratio(shape(picture))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.line),
                        )
                    }))
            }))
            .overflow_y_scrollbar()
    }

    fn no_proof(
        &self,
        note: Option<&Evidence>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .justify_center()
            .px(px(36.))
            .child(icon("unproven", 26., p.doubt()))
            .child(div().mt(px(14.)).font_family(DISPLAY).font_weight(FontWeight::SEMIBOLD).text_size(px(19.)).child("There is nothing to look at"))
            .children(note.map(|n| div().mt(px(6.)).child(format!("The agent wrote: \u{201c}{}\u{201d}", n.summary))))
            .child(
                div()
                    .mt(px(6.))
                    .text_color(p.muted)
                    .child("Alibi saw no command, change or picture that backs this claim. Send it back to ask the agent for proof."),
            )
    }
}

/// Width over height, from the header of a PNG. Others get the usual shape of a screen.
fn shape(picture: &Image) -> f32 {
    let side = |at: usize| {
        picture
            .bytes
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32)
    };
    match (picture.format, side(16), side(20)) {
        (ImageFormat::Png, Some(w), Some(h)) if h > 0. => w / h,
        _ => 16. / 10.,
    }
}

/// How many characters fit in a line of a page this wide.
fn characters(width: Pixels, window: &Window) -> usize {
    let text = window.text_system();
    let size = px(12.5);
    let one = text.advance(text.resolve_font(&font(MONO)), size, 'm');
    let one = one.map_or(size * 0.6, |a| a.width);
    // The margins, and the place of the scrollbar.
    (((width - px(48.)) / one) as usize).max(24)
}

/// Programs draw lines and columns as wide as their terminal. The page is narrower, so what only
/// fills room gives way before any word does.
fn squeeze(line: &str, wide: usize) -> String {
    const LEAST: usize = 3;
    let mut over = line.chars().count().saturating_sub(wide);
    if over == 0 {
        return line.to_string();
    }
    let mut runs: Vec<(char, usize)> = Vec::new();
    for c in line.chars() {
        match runs.last_mut() {
            Some((last, n)) if *last == c => *n += 1,
            _ => runs.push((c, 1)),
        }
    }
    let fills = |c: char| {
        matches!(
            c,
            ' ' | '=' | '-' | '_' | '#' | '*' | '~' | '\u{2500}' | '\u{2501}' | '\u{23af}'
        )
    };
    // The longest first, so that a title stays in the middle of its line.
    while over > 0 {
        let longest = runs.iter_mut().filter(|(c, n)| fills(*c) && *n > LEAST);
        let Some((_, n)) = longest.max_by_key(|(_, n)| *n) else {
            break;
        };
        *n -= 1;
        over -= 1;
    }
    runs.iter()
        .flat_map(|(c, n)| std::iter::repeat_n(*c, *n))
        .collect()
}

/// Cuts a long line at a space if there is one near the end. The rest goes under it, a little in.
fn wrap(line: Line, wide: usize) -> Vec<Line> {
    const IN: &str = "    ";
    let mut out = Vec::new();
    let mut rest = line.text.to_string();
    while let Some((end, _)) = rest.char_indices().nth(wide) {
        let near = rest[..end].rfind(' ').filter(|at| *at > end / 2);
        let cut = near.map_or(end, |at| at + 1);
        // Only spaces before it would make no progress.
        let cut = if rest[..cut].trim().is_empty() {
            end
        } else {
            cut
        };
        let next = format!("{IN}{}", rest[cut..].trim_start());
        rest.truncate(cut);
        out.push(Line::new(
            std::mem::replace(&mut rest, next),
            line.tone,
            None,
        ));
    }
    out.push(Line::new(rest, line.tone, None));
    out
}

/// Text of any length: only the lines on screen are drawn.
fn page(
    lines: Rc<[Line]>,
    marks: Rc<HashSet<usize>>,
    keys: Option<(Option<usize>, UniformListScrollHandle, OnLine)>,
    p: &Palette,
) -> impl IntoElement + use<> {
    let p = *p;
    let total = lines.len();
    let (at, scroll, press) = match keys {
        Some((at, scroll, press)) => (at, Some(scroll), Some(press)),
        None => (None, None, None),
    };
    let widest = (0..total).max_by_key(|i| lines[*i].text.len());
    uniform_list("page", total, move |range: Range<usize>, _, _| {
        let row = |i: usize| {
            let start = start_of(&lines, i);
            let (l, whole) = (&lines[i], &lines[start]);
            let row = line(l, marks.contains(&start), &p);
            match press
                .clone()
                .filter(|_| whole.is_code() || l.tone == Tone::File)
            {
                None => row.into_any_element(),
                Some(press) => row
                    .id(("line", i))
                    .named(
                        match whole.is_code() {
                            true => format!("Comment on: {}", whole.code()),
                            false if l.folded => format!("Show {} again", l.text),
                            false => format!("Open {}", l.text),
                        },
                        &p,
                    )
                    // Tab would have to go through every line.
                    .tab_stop(false)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.select))
                    .when(at == Some(start), |d| d.bg(p.select).border_color(p.text))
                    .on_click(move |_, window, cx| press(i, window, cx))
                    .into_any_element(),
            }
        };
        range.map(row).collect::<Vec<_>>()
    })
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(widest)
    .when_some(scroll, |list, scroll| list.track_scroll(&scroll))
    .flex_1()
    .min_h_0()
    .pb(px(14.))
    .font_family(MONO)
    .text_size(px(12.5))
    .line_height(px(20.))
}

fn line(l: &Line, marked: bool, p: &Palette) -> Div {
    let (color, back) = match l.tone {
        Tone::Plain => (p.text, None),
        Tone::Quiet | Tone::Gap => (p.muted, None),
        Tone::Good => (p.text, None),
        Tone::Bad => (p.bad, None),
        Tone::BadLine => (p.bad, Some(p.bad.opacity(0.1))),
        Tone::Added => (p.good, Some(p.good.opacity(0.11))),
        Tone::Removed => (p.bad, Some(p.bad.opacity(0.11))),
        Tone::File => (p.text, Some(p.hover)),
    };
    let numbered = l.is_code() || l.goes_on;
    div()
        .flex()
        .min_w_full()
        .h(px(20.))
        .whitespace_nowrap()
        .text_color(color)
        .when_some(back, |d, b| d.bg(b))
        .border_l_2()
        .border_color(if marked { p.info } else { p.info.opacity(0.) })
        .when(numbered, |d| {
            let number = l.number.map(|n| n.to_string()).unwrap_or_default();
            d.child(
                div()
                    .w(px(48.))
                    .flex_none()
                    .pr(px(12.))
                    .text_right()
                    .text_color(p.muted.opacity(0.7))
                    .child(number),
            )
        })
        .when(!numbered, |d| d.px(px(20.)))
        .when(l.tone == Tone::File, |d| d.font_weight(FontWeight::MEDIUM))
        .when(l.folded, |d| d.text_color(p.muted))
        .map(|d| match l.text.split_at_checked(1) {
            // The sign stands apart from the code.
            Some((sign, code)) if numbered => {
                let inks = l.inks.iter().map(|(at, ink)| {
                    let color = match ink {
                        Ink::Word => p.info,
                        Ink::Text => p.text.blend(p.warn.opacity(0.6)),
                        Ink::Number => p.warn,
                        Ink::Comment => p.muted,
                    };
                    (at.start - 1..at.end - 1, HighlightStyle::color(color))
                });
                let code = StyledText::new(code.to_string()).with_highlights(inks);
                // With the parts told apart, the colour of the change is behind it.
                let plain = l.coloured;
                d.child(div().w(px(16.)).flex_none().child(sign.to_string()))
                    .child(div().when(plain, |d| d.text_color(p.text)).child(code))
            }
            _ => d.child(l.text.clone()),
        })
}

/// Program output. Lines that decide the result stand out.
fn output_lines(text: &str) -> Vec<Line> {
    text.trim_end()
        .lines()
        .map(|text| {
            let start = text.trim_start();
            let lower = start.to_ascii_lowercase();
            let none_failed = lower.contains(" 0 failed") || lower.contains("0 failures");
            let bad = start.starts_with(['×', '✗'])
                || lower.starts_with("fail")
                || lower.starts_with("error")
                || lower.contains("error:")
                || lower.contains("panicked at")
                || (lower.contains(" failed") && !none_failed);
            let tone = if start.starts_with('❯') {
                Tone::Bad
            } else if bad {
                Tone::BadLine
            } else if start.starts_with('✓')
                || lower.contains(" passed")
                || lower.ends_with("... ok")
            {
                Tone::Good
            } else if start.starts_with(['>', '=']) {
                Tone::Quiet
            } else {
                Tone::Plain
            };
            Line::new(text.replace('\t', "    "), tone, None)
        })
        .collect()
}

/// Cuts a long line of code like `wrap`, and what goes under it keeps its shape.
fn wrap_code(line: Line, wide: usize) -> Vec<Line> {
    // The numbers and the sign take room too.
    let wide = wide.saturating_sub(5).max(20);
    if !line.is_code() || line.text.chars().count() <= wide {
        return vec![line];
    }
    let whole = line.text.clone();
    let deep = whole.chars().skip(1).take_while(|c| *c == ' ').count();
    let deep = deep.min(wide / 3) + 5;
    let mut out: Vec<Line> = Vec::new();
    let mut rest = whole.to_string();
    // Where this part starts in the whole line, after the room it gets to stand under it.
    let (mut from, mut room) = (0, 0);
    let inks = line.inks;
    let part = |text: String, from: usize, room: usize| {
        let (len, mut part) = (text.len() - room, Line::new(text, line.tone, None));
        let own = inks.iter().filter_map(|(at, ink)| {
            let start = at.start.max(from);
            let end = at.end.min(from + len);
            (start < end).then(|| (start - from + room..end - from + room, *ink))
        });
        part.inks = own.collect();
        part.coloured = line.coloured;
        part
    };
    while let Some((end, _)) = rest.char_indices().nth(wide) {
        let near = rest[..end].rfind([' ', ',', '(', ';']);
        let near = near.filter(|at| *at > end / 2 && *at >= room);
        let cut = near.map_or(end, |at| at + 1);
        let left = rest[cut..].trim_start();
        let start = from + rest.len() - left.len() - room;
        let next = format!("{:deep$}{left}", "");
        rest.truncate(cut);
        out.push(part(std::mem::replace(&mut rest, next), from, room));
        (from, room) = (start, deep);
    }
    out.push(part(rest, from, room));
    for part in &mut out[1..] {
        part.goes_on = true;
    }
    out[0].number = line.number;
    out[0].whole = Some(whole);
    out
}

fn diff_lines(text: &str, wide: usize) -> Vec<Line> {
    let mut number = 1;
    // What is above the first hunk of a file is not code.
    let mut above = true;
    // What was and what is are two texts, and a comment can go on in one of them.
    let (mut code, mut was, mut is) = (None, false, false);
    let mut out = Vec::new();
    for line in text.lines() {
        let (text, tone, at) = if let Some(file) = file_in(line) {
            above = true;
            code = language(file);
            (was, is) = (false, false);
            (file.to_string(), Tone::File, None)
        } else if above
            && ["--- ", "+++ ", "index ", "new file", "deleted file"]
                .iter()
                .any(|s| line.starts_with(s))
        {
            continue;
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            above = false;
            (was, is) = (false, false);
            let start = hunk
                .split('+')
                .nth(1)
                .and_then(|s| s.split([',', ' ']).next());
            number = start.and_then(|n| n.parse().ok()).unwrap_or(1);
            if out.last().is_some_and(|l: &Line| l.tone == Tone::File) {
                continue;
            }
            (String::new(), Tone::Gap, None)
        } else if let Some(note) = line.strip_prefix("\\ ") {
            (format!("    {note}"), Tone::Quiet, None)
        } else if line.starts_with('-') {
            (line.replace('\t', "    "), Tone::Removed, None)
        } else {
            number += 1;
            let tone = if line.starts_with('+') {
                Tone::Added
            } else {
                Tone::Plain
            };
            (line.replace('\t', "    "), tone, Some(number - 1))
        };
        let mut line = Line::new(text, tone, at);
        if let Some(code) = code.filter(|_| line.is_code()) {
            // The sign is not part of it.
            let inside = if tone == Tone::Removed {
                &mut was
            } else {
                &mut is
            };
            let found = inks(line.code(), code, inside);
            if tone == Tone::Plain {
                was = is;
            }
            let moved = found
                .into_iter()
                .map(|(at, ink)| (at.start + 1..at.end + 1, ink));
            line.inks = moved.collect();
            line.coloured = true;
        }
        out.extend(wrap_code(line, wide));
    }
    out
}

/// Drops colour codes and what a progress line overwrote.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' if chars.next_if_eq(&'[').is_some() => {
                while chars.next_if(|c| !('@'..='~').contains(c)).is_some() {}
                chars.next();
            }
            '\x1b' => {}
            '\r' if chars.peek().is_some_and(|c| *c != '\n') => {
                out.truncate(out.rfind('\n').map_or(0, |i| i + 1));
            }
            '\r' => {}
            // Windows draws these as coloured pictures.
            '✔' => out.push('✓'),
            '✖' => out.push('×'),
            'ℹ' => out.push('·'),
            '\u{fe0f}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn colour_codes_and_overwritten_progress_are_dropped() {
        assert_eq!(
            without_escapes("a\x1b[1;32mb\x1b[0m\r\n10%\r100%\nend"),
            "ab\n100%\nend"
        );
    }

    #[test]
    fn a_line_that_says_zero_failed_is_not_red() {
        let tones: Vec<_> = output_lines("test result: ok. 3 passed; 0 failed\n2 passed, 1 failed")
            .iter()
            .map(|l| l.tone)
            .collect();
        assert!(tones == [Tone::Good, Tone::BadLine]);
    }

    #[test]
    fn what_only_fills_room_gives_way_before_words() {
        let rule = format!("{} 18 passed {}", "=".repeat(30), "=".repeat(30));
        let small = squeeze(&rule, 40);
        assert_eq!(small, format!("={0} 18 passed {0}", "=".repeat(14)));
        assert_eq!(squeeze("a.py ....      [ 66%]", 18), "a.py ....   [ 66%]");
        assert_eq!(squeeze("fits ======", 11), "fits ======");
        assert_eq!(squeeze("words that do not fit", 5), "words that do not fit");
    }

    #[test]
    fn a_long_word_far_to_the_right_ends() {
        for (wide, deep) in (20..60).flat_map(|w| (0..40).map(move |d| (w, d))) {
            let code = format!("{:deep$}{}", "", "x".repeat(90));
            let text = format!("diff --git a/a.ts b/a.ts\n@@ -1,1 +1,1 @@\n+{code}\n");
            let found: usize = (diff_lines(&text, wide).iter())
                .map(|l| l.text.matches('x').count())
                .sum();
            assert_eq!(found, 90, "{wide} {deep}");
        }
    }

    #[test]
    fn a_comment_that_was_removed_ends_there() {
        let text = "diff --git a/a.ts b/a.ts\n@@ -1,2 +1,2 @@\n-/* old\n+const a = 1;\n let b;\n\\ No newline at end of file\n";
        let lines = diff_lines(text, 80);
        let of = |i: usize| lines[i].inks.first().map(|(_, ink)| *ink);
        assert_eq!(of(1), Some(Ink::Comment));
        assert_eq!(of(2), Some(Ink::Word));
        assert_eq!(of(3), Some(Ink::Word));
        assert!(of(4).is_none() && lines[4].number.is_none());
    }

    #[test]
    fn a_line_that_is_cut_keeps_its_colours() {
        let code = "    const name = call(first, second, 'a text here', 'another text', 42);";
        let text = format!("diff --git a/a.ts b/a.ts\n@@ -1,1 +1,1 @@\n+{code}\n");
        let of = |wide| {
            let lines = diff_lines(&text, wide);
            assert!(wide > 80 || lines.len() > 3);
            let parts = lines
                .iter()
                .flat_map(|l| l.inks.iter().map(|(at, _)| l.text[at.clone()].to_string()));
            parts.collect::<String>()
        };
        assert_eq!(of(200), "const'a text here''another text'42");
        // Only the room at a cut is not there.
        assert_eq!(of(25).replace(' ', ""), of(200).replace(' ', ""));
    }

    #[test]
    fn code_that_looks_like_a_heading_is_shown() {
        let text = "diff --git a/a.sql b/a.sql\n--- a/a.sql\n+++ b/a.sql\n@@ -1,2 +1,1 @@\n--- a comment\n x\n+++ y\n";
        let lines = diff_lines(text, 80);
        let shown: Vec<_> = lines.iter().map(|l| &*l.text).collect();
        assert_eq!(shown, ["a.sql", "--- a comment", " x", "+++ y"]);
        let files = files_in(text);
        assert_eq!((files[0].added, files[0].removed), (1, 1));
        assert_ne!(files[0].mark, files_in(&text.replace("y", "z"))[0].mark);
    }

    #[test]
    fn a_long_line_of_code_is_still_one_line() {
        let long = "+    public function total(Cart $cart, Money $amount): Money {";
        let lines = diff_lines(
            &format!("diff --git a/x.php b/x.php\n@@ -1 +7 @@\n{long}"),
            40,
        );
        assert!(lines.len() > 2);
        assert!(lines.iter().all(|l| l.text.chars().count() <= 40));
        assert_eq!((lines[1].number, lines[1].code()), (Some(7), &long[1..]));
        assert_eq!(lines.iter().filter(|l| l.is_code()).count(), 1);
        assert_eq!(start_of(&lines, lines.len() - 1), 1);
        assert_eq!(start_of(&lines, 0), 0);
        let end = lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>();
        assert!(end.join("").ends_with("Money {"), "{end:?}");
    }

    #[test]
    fn a_long_line_is_cut_at_a_space_and_nothing_is_lost() {
        let cut = |text: &str, wide| -> Vec<String> {
            let line = Line::new(text.to_string(), Tone::Bad, None);
            let all = wrap(line, wide);
            assert!(all.iter().all(|l| l.tone == Tone::Bad));
            all.iter().map(|l| l.text.to_string()).collect()
        };
        assert_eq!(cut("short", 24), ["short"]);
        let text = "FAIL expiry.test.ts > rejects a coupon the day after it expires";
        let lines = cut(text, 30);
        assert!(lines.iter().all(|l| l.chars().count() <= 30), "{lines:?}");
        let words = |t: &str| t.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(words(&lines.join(" ")), words(text));
        // One word that never ends, with characters of several bytes, and only spaces.
        assert_eq!(cut(&"\u{e9}".repeat(70), 24).len(), 4);
        assert!(cut(&" ".repeat(90), 24).len() < 6);
    }
}
