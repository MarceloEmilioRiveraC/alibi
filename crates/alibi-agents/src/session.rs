//! One program running in a pseudo console, with its screen kept in memory.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::process::Job;

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// A panic elsewhere must not take the terminal down with it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Receives what the terminal itself has to say: answers to the program and its window title.
#[derive(Clone)]
pub struct Reply {
    writer: Writer,
    title: Arc<Mutex<String>>,
}

impl EventListener for Reply {
    fn send_event(&self, event: Event) {
        match event {
            // Programs ask the terminal questions (cursor position, protocols) and wait.
            Event::PtyWrite(text) => {
                let mut writer = lock(&self.writer);
                let _ = writer.write_all(text.as_bytes());
                let _ = writer.flush();
            }
            Event::Title(title) => *lock(&self.title) = title,
            Event::ResetTitle => lock(&self.title).clear(),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl From<Size> for PtySize {
    fn from(s: Size) -> Self {
        PtySize {
            rows: s.rows as u16,
            cols: s.cols as u16,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

type ExitHandler = Box<dyn FnOnce(u32) + Send>;

#[derive(Default)]
struct Exit {
    code: Option<u32>,
    handlers: Vec<ExitHandler>,
}

pub struct Session {
    /// The screen, for the renderer. Hold the lock briefly.
    pub term: Arc<Mutex<Term<Reply>>>,
    /// Set when the screen changed. The renderer clears it.
    pub dirty: Arc<AtomicBool>,
    pub bytes: Arc<AtomicU64>,
    writer: Writer,
    title: Arc<Mutex<String>>,
    exit: Arc<Mutex<Exit>>,
    pid: u32,
    // Dropped first, so the processes are gone before the console closes.
    job: Job,
    master: Box<dyn MasterPty + Send>,
}

/// `cmd.exe` ends a line at a line break and gives a meaning to some signs, even inside quotes.
/// Words for an agent say the same without them. The path of a file has to stay as it is, so one
/// with such a sign cannot be used.
fn for_cmd(arg: &str) -> Result<String, String> {
    let path = Path::new(arg);
    if path.is_absolute() && path.exists() {
        return match arg.contains(['%', '&', '^', '!']) {
            true => Err(format!("a script cannot be given this path: {arg}")),
            false => Ok(arg.into()),
        };
    }
    let plain = arg.chars().map(|c| match c {
        '\n' | '\r' => ' ',
        '"' => '\'',
        '%' => '\u{ff05}',
        '&' => '\u{ff06}',
        '<' => '\u{ff1c}',
        '>' => '\u{ff1e}',
        '^' => '\u{ff3e}',
        '|' => '\u{ff5c}',
        '!' => '\u{ff01}',
        c => c,
    });
    Ok(plain.collect())
}

impl Session {
    pub fn start(program: &str, args: &[String], cwd: &Path, size: Size) -> Result<Self, String> {
        let err = |e: &dyn std::fmt::Display| format!("could not start {program}: {e}");
        let pair = native_pty_system()
            .openpty(size.into())
            .map_err(|e| err(&e))?;
        let found = find(program).ok_or_else(|| format!("{program} was not found in PATH"))?;
        let script = found
            .extension()
            .is_some_and(|e| !e.eq_ignore_ascii_case("exe"));
        let plain: Vec<String>;
        let mut args = args;
        let mut command = if script {
            let mut shell = CommandBuilder::new("cmd.exe");
            // With `call`, the quotes around a program in a folder with spaces are not lost.
            shell.args(["/d", "/c", "call"]);
            shell.arg(&found);
            plain = args.iter().map(|a| for_cmd(a)).collect::<Result<_, _>>()?;
            args = &plain;
            shell
        } else {
            CommandBuilder::new(&found)
        };
        command.args(args);
        command.cwd(cwd);
        // A session opened from inside another agent must not believe it is nested in it.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("CLAUDE") {
                command.env_remove(name);
            }
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "alibi");

        let job = Job::new()?;
        let mut reader = pair.master.try_clone_reader().map_err(|e| err(&e))?;
        let writer: Writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(|e| err(&e))?));
        let mut child = pair.slave.spawn_command(command).map_err(|e| err(&e))?;
        drop(pair.slave);
        let pid = child.process_id().unwrap_or(0);
        let owned = child
            .as_raw_handle()
            .ok_or_else(|| "the new process has no handle".to_string())
            .and_then(|handle| job.take(handle, pid));
        if let Err(e) = owned {
            let _ = child.kill();
            return Err(err(&e));
        }

        let title = Arc::new(Mutex::new(String::new()));
        let config = Config {
            kitty_keyboard: true,
            ..Config::default()
        };
        let reply = Reply {
            writer: writer.clone(),
            title: title.clone(),
        };
        let term = Arc::new(Mutex::new(Term::new(config, &size, reply)));
        let dirty = Arc::new(AtomicBool::new(true));
        let bytes = Arc::new(AtomicU64::new(0));

        let (t, d, b) = (term.clone(), dirty.clone(), bytes.clone());
        std::thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut buffer = vec![0u8; 64 * 1024];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                parser.advance(&mut *lock(&t), &buffer[..n]);
                b.fetch_add(n as u64, Ordering::Relaxed);
                d.store(true, Ordering::Release);
            }
        });

        let exit = Arc::new(Mutex::new(Exit::default()));
        let (ex, d) = (exit.clone(), dirty.clone());
        std::thread::spawn(move || {
            let code = child.wait().map_or(1, |status| status.exit_code());
            let handlers = {
                let mut exit = lock(&ex);
                exit.code = Some(code);
                std::mem::take(&mut exit.handlers)
            };
            d.store(true, Ordering::Release);
            handlers.into_iter().for_each(|handler| handler(code));
        });

        Ok(Self {
            term,
            dirty,
            bytes,
            writer,
            title,
            exit,
            pid,
            job,
            master: pair.master,
        })
    }

    pub fn write(&self, bytes: &[u8]) {
        let mut writer = lock(&self.writer);
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    pub fn paste(&self, text: &str) {
        let text = text
            .replace("\r\n", "\r")
            .replace('\n', "\r")
            .replace('\x1b', "");
        if self.mode().contains(TermMode::BRACKETED_PASTE) {
            self.write(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.write(text.as_bytes());
        }
    }

    pub fn mode(&self) -> TermMode {
        *lock(&self.term).mode()
    }

    pub fn resize(&self, size: Size) {
        let _ = self.master.resize(size.into());
        lock(&self.term).resize(size);
        self.dirty.store(true, Ordering::Release);
    }

    /// The visible text, which is older output after `scroll`.
    pub fn screen(&self) -> String {
        let term = lock(&self.term);
        let mut out = String::new();
        let mut line = None;
        for cell in term.renderable_content().display_iter {
            if line.is_some_and(|l| l != cell.point.line) {
                out.truncate(out.trim_end_matches(' ').len());
                out.push('\n');
            }
            line = Some(cell.point.line);
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                out.push(cell.c);
            }
        }
        out.trim_end().to_string()
    }

    /// What is written in the box where Claude Code takes the next message, wherever the user
    /// has scrolled to. Nothing when the box is not there, as while it shows a list or a question.
    pub fn box_text(&self) -> Option<String> {
        let term = lock(&self.term);
        let grid = term.grid();
        let row = |line: usize| {
            let row = &grid[Line(line as i32)];
            let cell = |column| &row[Column(column)];
            // An example in grey is not something the user wrote.
            let grey = |column| cell(column).flags.contains(Flags::DIM);
            let mut text = String::new();
            for column in 0..term.columns() {
                // The cursor can stand on the first letter of the example.
                let cursor = cell(column).flags.contains(Flags::INVERSE)
                    && column + 1 < term.columns()
                    && grey(column + 1);
                if grey(column) || cursor {
                    text.push(' ');
                    continue;
                }
                text.push(cell(column).c);
                text.extend(cell(column).zerowidth().into_iter().flatten());
            }
            text
        };
        let rows: Vec<String> = (0..term.screen_lines()).map(row).collect();
        written_in_box(&rows)
    }

    /// Moves through the scrollback. Positive goes back in time.
    pub fn scroll(&self, lines: i32) {
        lock(&self.term).scroll_display(Scroll::Delta(lines));
        self.dirty.store(true, Ordering::Release);
    }

    /// Selects from one visible cell to another, both `(column, row)` and both included.
    pub fn select(&self, from: (usize, usize), to: (usize, usize)) {
        let (from, to) = if (from.1, from.0) <= (to.1, to.0) {
            (from, to)
        } else {
            (to, from)
        };
        let mut term = lock(&self.term);
        let offset = term.grid().display_offset() as i32;
        let point = |(col, row): (usize, usize)| {
            let col = col.min(term.columns().saturating_sub(1));
            let row = row.min(term.screen_lines().saturating_sub(1));
            Point::new(Line(row as i32 - offset), Column(col))
        };
        let (start, end) = (point(from), point(to));
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
        self.dirty.store(true, Ordering::Release);
    }

    pub fn clear_selection(&self) {
        lock(&self.term).selection = None;
        self.dirty.store(true, Ordering::Release);
    }

    pub fn selection_text(&self) -> Option<String> {
        lock(&self.term).selection_to_string()
    }

    /// The title the program gave its window, empty if none.
    pub fn title(&self) -> String {
        lock(&self.title).clone()
    }

    /// `None` while the program runs.
    pub fn exit_code(&self) -> Option<u32> {
        lock(&self.exit).code
    }

    /// Calls `handler` once with the exit code, at once if the program already ended.
    pub fn on_exit(&self, handler: impl FnOnce(u32) + Send + 'static) {
        let mut exit = lock(&self.exit);
        match exit.code {
            Some(code) => {
                drop(exit);
                handler(code);
            }
            None => exit.handlers.push(Box::new(handler)),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Everything this session is running now, including orphaned grandchildren.
    pub fn process_ids(&self) -> Vec<u32> {
        self.job.process_ids()
    }
}

/// npm installs `claude` next to `claude.cmd`; only the second one runs on Windows.
pub fn find(program: &str) -> Option<PathBuf> {
    let given = Path::new(program);
    if given.extension().is_some() && given.is_file() {
        return Some(given.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| ["exe", "cmd"].map(|ext| dir.join(program).with_extension(ext)))
        .find(|path| path.is_file())
        .or_else(|| (program == "codex").then(codex_of_the_app).flatten())
}

/// The app of OpenAI brings its own Codex, in a folder for each version and not in PATH.
fn codex_of_the_app() -> Option<PathBuf> {
    let all = Path::new(&std::env::var_os("LOCALAPPDATA")?).join("OpenAI/Codex/bin");
    let versions = std::fs::read_dir(all).ok()?.flatten();
    let programs = versions.map(|v| v.path().join("codex.exe"));
    let newest = programs.filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)));
    newest.max().map(|(_, path)| path)
}

/// The box is the last thing between two lines, and starts with the mark of the prompt.
fn written_in_box(rows: &[String]) -> Option<String> {
    let is_line = |row: &String| row.starts_with(&"\u{2500}".repeat(10));
    let end = rows.iter().rposition(is_line)?;
    let start = rows[..end].iter().rposition(is_line)?;
    let inside = rows.get(start + 1..end)?;
    let first = inside.first()?.strip_prefix('\u{276f}')?;
    let rest = inside[1..].iter().map(String::as_str);
    let lines: Vec<&str> = std::iter::once(first).chain(rest).map(str::trim).collect();
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_is_read_only_when_it_is_there() {
        let line = "\u{2500}".repeat(40);
        let screen = |inside: &[&str]| {
            let mut rows = vec!["\u{276f} an older message".to_string(), line.clone()];
            rows.extend(inside.iter().map(|r| r.to_string()));
            rows.extend([line.clone(), "  auto mode on".into()]);
            rows
        };
        let read = |inside: &[&str]| written_in_box(&screen(inside));
        assert_eq!(read(&["\u{276f}\u{a0}   "]).as_deref(), Some(""));
        assert_eq!(read(&["\u{276f} abc", "  "]).as_deref(), Some("abc\n"));
        // A new line and nothing else is a draft too.
        assert_eq!(read(&["\u{276f} ", "  "]).as_deref(), Some("\n"));
        assert_eq!(read(&["  Do you want to go on?", "\u{276f} 1. Yes"]), None);
        let menu = ["  Select model", "\u{276f} 7. Haiku", "  enter to save"];
        assert_eq!(written_in_box(&menu.map(Into::into)), None);
    }
}
