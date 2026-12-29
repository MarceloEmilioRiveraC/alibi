//! Going back on what an agent did to the files. A copy is kept at every message to Claude Code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use alibi_core::*;
use alibi_evidence::checkpoint::{How, Moved, forget, go_back, keep, kept, since};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::menu::Undo;
use crate::overlay::Overlay;
use crate::theme::{palette, px};
use crate::ui::*;

/// The hook that waits gives up after six seconds, and then nobody hears why.
const PATIENCE: Duration = Duration::from_secs(4);

/// The copy that is being made for a session.
#[derive(Default)]
pub struct Keeping {
    /// It took too long and somebody writes already, so it is not how things were before.
    late: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
}

impl Keeping {
    pub fn start(root: &str, who: &str, oldest: Millis) -> Self {
        let keeping = Self::default();
        let (late, done) = (keeping.late.clone(), keeping.done.clone());
        let (root, who) = (PathBuf::from(root), who.to_string());
        // Now, and not when the thread gets its turn: the message comes after this.
        let at = now();
        std::thread::spawn(move || {
            // A folder without git has none, and the sheet says so.
            let _ = keep(&root, &who, at, &|| !late.load(Ordering::SeqCst));
            if let Ok(mut is) = done.0.lock() {
                *is = true;
            }
            done.1.notify_all();
            forget(&root, oldest);
        });
        keeping
    }

    /// Before the first tool that may write.
    pub fn wait(&self) {
        // Nobody waits twice for the same slow one.
        if self.late.load(Ordering::SeqCst) {
            return;
        }
        let Ok(is) = self.done.0.lock() else {
            return;
        };
        let waited = self.done.1.wait_timeout_while(is, PATIENCE, |is| !*is);
        if !waited.is_ok_and(|(is, _)| *is) {
            self.late.store(true, Ordering::SeqCst);
        }
    }
}

/// Whether this tool of Claude Code only reads.
pub fn only_reads(tool: &str) -> bool {
    ["Read", "Grep", "Glob", "WebSearch", "WebFetch"].contains(&tool)
}

struct Found {
    checkpoint: String,
    /// Those of this work first.
    files: Vec<Moved>,
}

pub struct Back {
    task: Id,
    folder: PathBuf,
    /// `None` while git is asked.
    found: Option<Result<Found, String>>,
    chosen: BTreeSet<String>,
    problem: Option<String>,
    busy: bool,
}

const NONE: &str = "Alibi has no copy from before this work. It keeps one at each message to \
                    a session with a terminal, in folders with git.";

const MISSED: &str = "Alibi could not copy the files in time at the message that began this work, \
                      so there is nothing to go back to.";

/// The names in `moved` that this work wrote in. An agent calls them by their whole path.
fn written(folder: &Path, moved: &[Moved], edited: &[String]) -> BTreeSet<String> {
    let plain = |path: &str| path.replace('\\', "/").to_lowercase();
    let home = plain(&folder.display().to_string());
    let home = format!("{}/", home.trim_end_matches('/'));
    let edited: BTreeSet<String> = edited
        .iter()
        .map(|path| {
            let path = plain(path);
            path.strip_prefix(&home).unwrap_or(&path).to_string()
        })
        .collect();
    let all = moved.iter().map(|m| m.path.clone());
    all.filter(|path| edited.contains(&plain(path))).collect()
}

/// The last copy from before this work.
fn look(folder: &Path, who: &str, began: Millis) -> Result<Found, String> {
    let all = kept(folder, who);
    let before = all.into_iter().rev().find(|c| c.at <= began).ok_or(NONE)?;
    // An older one would take back the work before this too.
    let checkpoint = before.id.ok_or(MISSED)?;
    let files = since(folder, &checkpoint)?;
    Ok(Found { checkpoint, files })
}

impl Alibi {
    pub fn open_back(&mut self, id: Id, cx: &mut Context<Self>) {
        self.leave_sheet(cx);
        let Some(task) = self.world.tasks.get(&id) else {
            return;
        };
        let lead = self.world.agents.get(&self.lead_of(task.agent_id));
        let (Some(lead), Some(agent)) = (lead, self.world.agents.get(&task.agent_id)) else {
            return;
        };
        let (folder, began) = (PathBuf::from(&lead.cwd), task.created_at);
        let who = lead.external_id.clone().unwrap_or_default();
        let own_place = agent.cwd != lead.cwd;
        let edited = self.world.edited_files(task);
        self.overlay = Some(Overlay::Back(Back {
            task: id,
            folder: folder.clone(),
            found: None,
            chosen: BTreeSet::new(),
            problem: None,
            busy: false,
        }));
        cx.notify();
        if self.is_demo() {
            let files = self.files_of_change(id);
            let one = |f: &crate::proof::ChangedFile| Moved {
                path: f.name.clone(),
                how: How::Changed,
            };
            let mut files: Vec<Moved> = files.iter().map(one).collect();
            let edited = files.iter().map(|m| m.path.clone()).collect::<Vec<_>>();
            files.push(Moved {
                path: "docs/notes.md".into(),
                how: How::New,
            });
            let checkpoint = String::new();
            return self.found_back(id, Ok(Found { checkpoint, files }), &edited, cx);
        }
        if own_place {
            let why =
                "It worked in a copy of the project of its own, so your files are as they were.";
            return self.found_back(id, Err(why.into()), &[], cx);
        }
        let found = cx.background_spawn(async move { look(&folder, &who, began) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| this.found_back(id, found, &edited, cx));
        })
        .detach();
    }

    fn found_back(
        &mut self,
        id: Id,
        mut found: Result<Found, String>,
        edited: &[String],
        cx: &mut Context<Self>,
    ) {
        if let Some(Overlay::Back(b)) = &mut self.overlay
            && b.task == id
        {
            if let Ok(found) = &mut found {
                b.chosen = written(&b.folder, &found.files, edited);
                found
                    .files
                    .sort_by_key(|m| (!b.chosen.contains(&m.path), m.path.clone()));
            }
            b.found = Some(found);
            cx.notify();
        }
    }

    /// Whether the session still writes in the files.
    fn is_at_it(&self, task: Id) -> bool {
        let task = self.world.tasks.get(&task);
        let lead = task.map(|t| self.lead_of(t.agent_id));
        lead.is_some_and(|lead| {
            let children = self.world.children(Some(lead)).map(|a| a.state);
            let own = self.world.agents.get(&lead).map(|a| a.state);
            own.into_iter()
                .chain(children)
                .any(|s| s == AgentState::Working)
        })
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        let demo = self.is_demo();
        let Some(Overlay::Back(b)) = &self.overlay else {
            return;
        };
        let at_it = !demo && self.is_at_it(b.task);
        let Some(Overlay::Back(b)) = &mut self.overlay else {
            return;
        };
        let Some(Ok(found)) = b.found.as_ref().filter(|_| !b.busy) else {
            return;
        };
        b.problem = match b.chosen.is_empty() {
            true => Some("Choose at least one file."),
            _ if at_it => Some("It is working right now. Stop it first, or wait until it ends."),
            _ if demo => Some("This is the demo, so there are no files behind it."),
            _ => None,
        }
        .map(String::from);
        if b.problem.is_some() {
            return cx.notify();
        }
        b.busy = true;
        let files: Vec<String> = b.chosen.iter().cloned().collect();
        let (task, folder, checkpoint) = (b.task, b.folder.clone(), found.checkpoint.clone());
        self.travel(Some(task), folder, checkpoint, files, cx);
    }

    /// Leaves the files as they were in that copy. `sheet` is the work that has it open, and
    /// nobody when this takes back an earlier one.
    pub fn travel(
        &mut self,
        sheet: Option<Id>,
        folder: PathBuf,
        checkpoint: String,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let (dir, names, to) = (folder.clone(), files.clone(), checkpoint.clone());
        let done = cx.background_spawn(async move { go_back(&dir, &to, &names) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                let open = match &mut this.overlay {
                    Some(Overlay::Back(b)) if Some(b.task) == sheet => Some(b),
                    _ => None,
                };
                match (done, open) {
                    (Ok(now), open) => {
                        if open.is_some() {
                            this.overlay = None;
                        }
                        let total = count(files.len(), "file", "files");
                        this.did(match sheet {
                            Some(_) => Undo::WentBack(folder, now, files),
                            None => Undo::Said(format!("{total} as before going back.")),
                        });
                        // What was proven may not hold with other files.
                        this.look_at_all();
                    }
                    (Err(stopped), Some(b)) if stopped.before.is_none() => {
                        b.busy = false;
                        b.problem = Some(stopped.why);
                    }
                    (Err(stopped), open) => {
                        if open.is_some() {
                            this.overlay = None;
                        }
                        // Some went back, so there is something to undo. If this was the undo, it
                        // can be tried again.
                        if let Some(before) = stopped.before {
                            let copy = if sheet.is_some() { before } else { checkpoint };
                            this.did(Undo::WentBack(folder, copy, files));
                            this.look_at_all();
                        }
                        this.problem = Some(format!("Not all went back: {}", stopped.why));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lets go of every copy in the projects that Alibi knows.
    pub fn forget_copies(&self) {
        let agents = self.world.agents.values();
        let folders: BTreeSet<PathBuf> = agents.map(|a| a.cwd.clone().into()).collect();
        std::thread::spawn(move || folders.iter().for_each(|dir| forget(dir, Millis::MAX)));
    }

    pub fn draw_back(&self, b: &Back, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let found = b.found.as_ref().and_then(|f| f.as_ref().ok());
        let files = found.map(|f| f.files.clone()).unwrap_or_default();
        let can = !files.is_empty();
        let about = match &b.found {
            None => "Asking git".to_string(),
            Some(Err(why)) => why.clone(),
            Some(Ok(_)) if !can => "Your files are already as they were before this work.".into(),
            Some(Ok(_)) => "The chosen files go back to how they were before the message that \
                            began this work, with all that came later in them. Your branch and \
                            your commits stay, and you can undo it."
                .into(),
        };
        let mut later = false;
        let some = b.chosen.len();
        let tall = px((files.len() as f32 * 28. + 30.).min(260.));
        let rows = files.into_iter().enumerate().map(|(i, m)| {
            let on = b.chosen.contains(&m.path);
            later |= !on;
            let word = match m.how {
                How::New => "will be deleted",
                How::Changed => "changed",
                How::Gone => "comes back",
            };
            let path = m.path.clone();
            picked_row(("back", i), &m.path, word, on, &p).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(Overlay::Back(b)) = &mut this.overlay
                        && !b.busy
                        && !b.chosen.remove(&path)
                    {
                        b.chosen.insert(path.clone());
                    }
                    cx.notify();
                },
            ))
        });
        let rows: Vec<_> = rows.map(in_sight).collect();
        let small = || div().mt(px(10.)).text_size(px(12.5)).text_color(p.muted);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .p(px(24.))
            .child(Self::sheet_title("Go back"))
            .child(div().mt(px(6.)).text_color(p.muted).child(about))
            .when(can, |d| {
                d.child(
                    div()
                        .mt(px(12.))
                        .flex_shrink_1()
                        .h(tall)
                        .min_h(tall.min(px(62.)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .size_full()
                                .children(rows)
                                .overflow_y_scrollbar(),
                        ),
                )
                .children(later.then(|| {
                    small().child(
                        "Those not chosen changed too, by you, by a command or by another agent.",
                    )
                }))
                .child(small().child(
                    "The agent is not told. Secrets, files over 20 MB and what git ignores stay \
                     as they are.",
                ))
            })
            .children(
                b.problem
                    .as_ref()
                    .map(|why| div().mt(px(10.)).text_color(p.bad).child(why.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .pt(px(16.))
                    .when(can, |d| {
                        let word = match b.busy {
                            true => "Going back".to_string(),
                            false => format!("Go back in {}", count(some, "file", "files")),
                        };
                        d.child(
                            button("back-now", "back", &word, "", true, &p)
                                .when(b.busy || some == 0, |b| b.opacity(0.6))
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                    })
                    .child(
                        button("cancel", "close", "Close", "Esc", false, &p).on_click(
                            cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn only_the_files_of_the_work_are_chosen() {
        let moved = ["src/A.rs", "mine.txt"].map(|path| Moved {
            path: path.into(),
            how: How::Changed,
        });
        let edited = ["C:\\work\\shop\\src\\a.rs", "C:\\work\\other\\mine.txt"];
        let chosen = written(
            Path::new("C:\\Work\\shop"),
            &moved,
            &edited.map(String::from),
        );
        assert_eq!(chosen, BTreeSet::from(["src/A.rs".to_string()]));
    }

    #[test]
    fn a_copy_that_comes_late_does_not_count() {
        let keeping = Keeping::default();
        *keeping.done.0.lock().unwrap() = true;
        keeping.wait();
        assert!(!keeping.late.load(Ordering::SeqCst));
        *keeping.done.0.lock().unwrap() = false;
        keeping.wait();
        assert!(keeping.late.load(Ordering::SeqCst));
    }
}
