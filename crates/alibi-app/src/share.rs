//! Taking the work somewhere else: the proof as text for a pull request or a chat, and the files
//! to an editor.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use alibi_agents::find;
use alibi_core::{Task, *};
use alibi_recorder::Diff;
use gpui_kit::*;

use crate::app::Alibi;
use crate::review::sentence;
use crate::ui::*;

/// Editors that open a folder and a line, by the program they put in the path.
pub const EDITORS: [(&str, &str); 5] = [
    ("VS Code", "code"),
    ("Cursor", "cursor"),
    ("Windsurf", "windsurf"),
    ("Zed", "zed"),
    ("VSCodium", "codium"),
];

/// The ones this computer has.
pub fn editors() -> Vec<(&'static str, &'static str)> {
    let here = |(_, program): &(&str, &str)| find(program).is_some();
    EDITORS.into_iter().filter(here).collect()
}

/// One line, that no sign of Markdown can break in two or turn into something else.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        for c in word.chars() {
            if matches!(
                c,
                '\\' | '*' | '_' | '[' | ']' | '<' | '>' | '`' | '|' | '#'
            ) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// A command as code, however many quotes it has.
fn code(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let quotes = "`".repeat(longest + 1);
    match longest {
        0 => format!("{quotes}{text}{quotes}"),
        _ => format!("{quotes} {text} {quotes}"),
    }
}

/// What was claimed, how each claim stands and what shows it. Never that the work is correct.
pub fn proof_text(world: &World, task: &Task, diff: Option<&Diff>) -> String {
    let verdict = world.verdict(task);
    let mut out = format!(
        "### {}: {}\n\n{}\n",
        plain(&task.title),
        verdict_word(verdict).to_lowercase(),
        sentence(world, task)
    );
    let claims = world.claims(task.id);
    if !claims.is_empty() {
        out.push('\n');
    }
    for claim in claims {
        let mark = match world.claim_verdict(task, claim.id) {
            _ if world.is_look(claim.id) => "To look at",
            Verdict::Proven => "\u{2705} Proven",
            Verdict::Failed => "\u{274c} Failed",
            Verdict::Outdated => "\u{1f552} Out of date",
            Verdict::Unproven => "\u{2754} No evidence",
        };
        out += &format!("- {mark}: **{}**", plain(&claim.text));
        let newest = (world.evidence(claim.id).iter()).max_by_key(|e| (e.created_at, e.id));
        if let Some(e) = newest {
            let what = match e.kind {
                EvidenceKind::Command if !e.subject.is_empty() => {
                    // The summary often begins with the command itself.
                    let result = match e.summary.split_once(": ") {
                        Some((of, result)) if e.subject.starts_with(of) => result,
                        _ => &e.summary,
                    };
                    format!("{}: {}", code(&e.subject), plain(result))
                }
                _ => plain(&e.summary),
            };
            out += &format!("  \n  {what} ({})", checked_by(e).to_lowercase());
        }
        out.push('\n');
    }
    if let Some(d) = diff.filter(|d| d.files > 0) {
        let files = count(d.files, "file", "files");
        out += &format!(
            "\nChanged {files}: {} added, {} removed.\n",
            d.added, d.removed
        );
        for test in d.rewritten_tests() {
            out += &format!("It also rewrote the test {}.\n", code(test));
        }
    }
    if diff.is_none() && world.edited(task) {
        out += "\nIt also changed files. They were not read yet when this was copied.\n";
    }
    if let Some(report) = world.report(task.id) {
        let parts = [
            ("Works now", &report.done),
            ("Left for a person", &report.yours),
            ("Missing or not checked", &report.missing),
        ];
        if parts.iter().any(|(_, points)| !points.is_empty()) {
            out += "\n**In the words of the agent, which nobody checked**\n";
        }
        for (title, points) in parts {
            for point in points {
                out += &format!("- {title}: {}\n", plain(point));
            }
        }
    }
    out
}

impl Alibi {
    pub fn copy_proof(&mut self, task: Id, cx: &mut Context<Self>) {
        let Some(task) = self.world.tasks.get(&task) else {
            return;
        };
        let diff = self.diffs.get(&task.id).map(|d| &**d);
        let text = proof_text(&self.world, task, diff);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.did(crate::menu::Undo::Copied);
        cx.notify();
    }

    /// Opens the folder of an agent, and one of its files at a line, in the editor of the user.
    pub fn open_in_editor(
        &mut self,
        agent: Id,
        file: Option<(&str, Option<u32>)>,
        cx: &mut Context<Self>,
    ) {
        if self.is_demo() {
            self.problem = Some("This is the demo, so there are no files behind it.".into());
            return cx.notify();
        }
        let Some(folder) = self.world.agents.get(&agent).map(|a| PathBuf::from(&a.cwd)) else {
            return;
        };
        let file = file.map(|(file, line)| (inside(&folder, file), line));
        let gone = file.as_ref().map_or(&folder, |(file, _)| file);
        if !gone.exists() {
            self.problem = Some(format!("{} is not there any more.", gone.display()));
            return cx.notify();
        }
        let chosen = Some(&self.settings.editor).filter(|e| !e.is_empty());
        let program = match chosen {
            Some(program) => find(program),
            None => EDITORS.iter().find_map(|(_, program)| find(program)),
        };
        let Some(program) = program else {
            // Without an editor, at least where it is.
            return cx.reveal_path(gone);
        };
        let zed = program.file_stem().is_some_and(|name| name == "zed");
        let mut command = std::process::Command::new(program);
        const NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(NO_WINDOW).arg(&folder);
        if let Some((file, line)) = file {
            let line = line.map_or(String::new(), |n| format!(":{n}"));
            if !zed {
                command.arg("-g");
            }
            command.arg(format!("{}{line}", file.display()));
        }
        if let Err(e) = command.spawn() {
            self.problem = Some(format!("The editor did not open: {e}"));
        }
        cx.notify();
    }
}

/// Where a file is, written from the folder of its project or in full.
fn inside(folder: &Path, file: &str) -> PathBuf {
    folder.join(file.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn words_of_an_agent_stay_words() {
        assert_eq!(plain("a *b*\n# c | <d>"), "a \\*b\\* \\# c \\| \\<d\\>");
        assert_eq!(code("npm test"), "`npm test`");
        assert_eq!(code("echo `date`"), "`` echo `date` ``");
    }

    #[test]
    fn the_text_says_what_failed_and_what_shows_it() {
        let mut world = World::default();
        let history = alibi_sim::Simulator::new(7).history(30, now());
        history.into_iter().for_each(|c| world.apply(c));
        let mut found = Vec::new();
        for task in world.tasks.values().filter(|t| t.finished_at.is_some()) {
            let text = proof_text(&world, task, None);
            assert!(text.contains(&plain(&task.title)), "{text}");
            for claim in world.claims(task.id) {
                assert!(text.contains(&plain(&claim.text)), "{text}");
            }
            found.push((world.verdict(task), text));
        }
        assert!(
            found
                .iter()
                .any(|(v, t)| *v == Verdict::Proven && t.contains("\u{2705} Proven"))
        );
        assert!(
            found
                .iter()
                .all(|(v, t)| *v != Verdict::Proven || !t.contains("\u{274c}"))
        );
    }
}
