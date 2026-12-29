//! What no agent may do, whatever its instructions say. No model reads these: a few plain rules do,
//! so a weak model cannot forget one. They stop mistakes, and not somebody who looks for a way
//! around them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Id;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// These words in a command, in this order.
    #[default]
    Command,
    /// Changing a file with this name.
    File,
    /// Writing this in a file.
    Text,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Block {
    pub id: Id,
    pub what: What,
    pub has: String,
    /// What the agent is told to do instead.
    pub why: String,
    pub on: bool,
    /// An agent proposed it, and the user has not said yes.
    pub proposed: bool,
}

impl Block {
    /// What is wrong with it, for whoever writes it.
    pub fn check(&self) -> Result<(), String> {
        let has = self.has.trim();
        let real = has.chars().filter(|c| c.is_alphanumeric()).count();
        // One letter would stop nearly everything.
        if real < 2 {
            return Err("Write at least two letters of what to stop".into());
        }
        if has.len() > 200 || self.why.len() > 400 {
            return Err("That is too long".into());
        }
        if self.what == What::Command && (parts(has).len() != 1 || has.contains('>')) {
            return Err("Write one command, without | or && or >".into());
        }
        Ok(())
    }

    /// The words for the agent that was stopped.
    pub fn says(&self) -> String {
        let has = self.has.trim();
        let what = match self.what {
            What::Command => format!("the user blocked commands with \"{has}\""),
            What::File => format!("the user blocked changes to \"{has}\""),
            What::Text => format!("the user blocked writing \"{has}\""),
        };
        let why = self.why.trim();
        let gap = if why.is_empty() { "" } else { " " };
        format!(
            "Not allowed: {what}.{gap}{why} Do not look for a way around it. If you need it, say so."
        )
    }

    fn stops_command(&self, all: &[Words]) -> bool {
        let wanted = parts(&self.has);
        let Some(wanted) = wanted.first() else {
            return false;
        };
        all.iter().any(|words| is_like(wanted, words))
    }

    fn stops_file(&self, root: &str, path: &str) -> bool {
        let plain = |t: &str| t.trim().replace('\\', "/").to_lowercase();
        // The folder of the project does not count, neither here nor there.
        let root = plain(root);
        let inside = |full: &str| {
            let rest = full.strip_prefix(root.trim_end_matches('/'));
            let rest = rest.filter(|r| r.starts_with('/')).unwrap_or(full);
            rest.trim_start_matches("./")
                .trim_start_matches('/')
                .to_string()
        };
        let (has, path) = (inside(&plain(&self.has)), inside(&plain(path)));
        // From any folder on, so it does not matter where the project is.
        let mut has = has.as_str();
        while let Some(rest) = has.strip_prefix("**/") {
            has = rest;
        }
        let has = has.trim_end_matches("/**").trim_end_matches('/');
        let near = has.replace("/**/", "/");
        let starts = path.match_indices('/').map(|(at, _)| at + 1);
        // A folder stops everything in it.
        std::iter::once(0).chain(starts).any(|at| {
            [has, &near]
                .iter()
                .any(|h| fits(h, &path[at..]) || fits(&format!("{h}/*"), &path[at..]))
        })
    }

    fn times(&self, text: &str) -> usize {
        text.matches(self.has.trim()).count()
    }

    fn stops_text(&self, old: &str, new: &str) -> bool {
        // What was already there is not its doing.
        self.times(new) > self.times(old)
    }
}

type Words = Vec<String>;

/// What runs another program, which can be any of the words that follow.
const LAUNCHERS: [&str; 37] = [
    "sudo",
    "env",
    "time",
    "timeout",
    "nohup",
    "nice",
    "stdbuf",
    "command",
    "exec",
    "xargs",
    "find",
    "npx",
    "npm",
    "pnpm",
    "yarn",
    "bunx",
    "bun",
    "uv",
    "uvx",
    "poetry",
    "pipx",
    "dotnet",
    "docker",
    "if",
    "then",
    "else",
    "while",
    "do",
    "!",
    "{",
    "foreach-object",
    "%",
    "where-object",
    "start-process",
    "invoke-command",
    "watch",
    "winpty",
];
const RUNNERS: [&str; 6] = ["bash", "sh", "zsh", "powershell", "pwsh", "cmd"];
/// Options of git that stand before the word that says what to do, with a value of their own.
const VALUED: [&str; 5] = [
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
];
/// How many words after a program can be the one that says what to do.
const NEAR: usize = 3;
/// The `>` of a shell, which is not the one between quotes.
const INTO: &str = "\u{0}>";

/// `git` of `C:\Git\GIT.exe`.
fn program(word: &str) -> String {
    let word = word.to_lowercase();
    let name = word.rsplit(['/', '\\']).next().unwrap_or(&word);
    let ends = [".exe", ".cmd", ".bat", ".ps1"];
    let name = ends
        .iter()
        .find_map(|e| name.strip_suffix(e))
        .unwrap_or(name);
    name.to_string()
}

/// Whether a command does what the block says: the same program, the same thing to do, and the
/// rest of the words. Options count in any order.
fn is_like(wanted: &[String], words: &[String]) -> bool {
    let is_flag = |w: &String| w.starts_with('-');
    let flags: Vec<&String> = wanted.iter().filter(|w| is_flag(w)).collect();
    let mut plain = wanted.iter().filter(|w| !is_flag(w) && *w != "*");
    let has_flags = |words: &[String], name: &str| {
        let has: Vec<&String> = words.iter().filter(|w| is_flag(w)).collect();
        flags.iter().all(|w| same_flag(w, &has, name))
    };
    let Some(first) = plain.next().map(|w| program(w)) else {
        return has_flags(words, "");
    };
    let rest: Vec<String> = plain.map(|w| w.to_lowercase()).collect();
    let launched = words
        .first()
        .is_some_and(|w| LAUNCHERS.contains(&&*program(w)));
    let until = if launched { words.len() } else { 1 };
    (0..until.min(words.len())).any(|at| {
        let name = program(&words[at]);
        fits(&first, &name) && {
            let words = &words[at + 1..];
            has_flags(words, &name) && does(&rest, words, name == "git")
        }
    })
}

fn does(wanted: &[String], words: &[String], git: bool) -> bool {
    let Some((what, wanted)) = wanted.split_first() else {
        return true;
    };
    let mut plain = Vec::new();
    let mut skip = false;
    for word in words {
        let valued = git && plain.is_empty() && VALUED.contains(&&*word.to_lowercase());
        if !std::mem::replace(&mut skip, valued) && !word.starts_with('-') {
            plain.push(word.to_lowercase());
        }
    }
    // `git stash push` is not `git push`, so there the first one has to be the first.
    let near = if git { 1 } else { NEAR };
    (0..near.min(plain.len())).any(|at| {
        let mut after = plain[at + 1..].iter();
        fits(what, &plain[at]) && wanted.iter().all(|want| after.any(|w| fits(want, w)))
    })
}

/// `-r -f` and `-fr` have the `-rf`, and `-D` is not `-d`.
fn same_flag(wanted: &str, has: &[&String], program: &str) -> bool {
    let letters = |f: &str| {
        let short = f.strip_prefix('-').filter(|r| !r.starts_with('-'));
        let short = short.filter(|r| (1..=3).contains(&r.len()));
        short
            .filter(|r| r.chars().all(|c| c.is_ascii_alphabetic()))
            .map(str::to_string)
    };
    // The same in one letter and in a word, where that is known.
    let long = |c: char| match (program, c) {
        ("git" | "rm" | "cp", 'f') => ["--force", "-force"].as_slice(),
        ("rm" | "cp", 'r' | 'R') => ["--recursive", "-recurse"].as_slice(),
        _ => &[],
    };
    let short_of = |c: char| {
        has.iter().any(|f| {
            letters(f).is_some_and(|f| f.contains(c)) || long(c).contains(&&*f.to_lowercase())
        })
    };
    if let Some(all) = letters(wanted.trim_end_matches('*'))
        && all.chars().all(short_of)
    {
        return true;
    }
    if wanted == "--force" && !long('f').is_empty() && short_of('f') {
        return true;
    }
    has.iter().any(|flag| {
        // The case of one letter says which of two options it is.
        let one = letters(wanted).is_some() && letters(flag).is_some();
        let (wanted, flag) = match one {
            true => (wanted.to_string(), flag.to_string()),
            false => (wanted.to_lowercase(), flag.to_lowercase()),
        };
        fits(&wanted, &flag)
            || flag
                .split_once('=')
                .is_some_and(|(name, _)| fits(&wanted, name))
    })
}

/// The commands of a line, each with its words, as a shell would part them. What is between
/// quotes is one word, so naming a command in a message does not count as running it. Neither do
/// comments, nor a text that is only given to a command.
fn commands(line: &str) -> Vec<Words> {
    fn read(line: &str, depth: u8, out: &mut Vec<Words>) {
        for words in parts(line) {
            // `CI=1 git push`
            let set = |w: &String| {
                w.split_once('=').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                })
            };
            let words: Words = words.into_iter().skip_while(set).collect();
            let Some(first) = words.first().map(|w| program(w)) else {
                continue;
            };
            let runner = |w: &String| RUNNERS.contains(&&*program(w));
            let until = if LAUNCHERS.contains(&&*first) {
                words.len()
            } else {
                1
            };
            if depth < 3
                && let Some(at) = words[..until].iter().position(runner)
            {
                let runs = |w: &String| {
                    let w = w.to_lowercase();
                    ["-c", "-lc", "-ic", "/c", "//c", "-command"].contains(&&*w)
                };
                if let Some(from) = words[at..].iter().position(runs) {
                    read(&words[at + from + 1..].join(" "), depth + 1, out);
                }
            }
            out.push(words);
        }
    }
    let mut out = Vec::new();
    read(line, 0, &mut out);
    out
}

/// The words between separators. A `>` is a word of its own, before the file it writes.
fn parts(line: &str) -> Vec<Words> {
    let line = line.replace("\r\n", "\n");
    let mut all: Vec<Words> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut ends: Vec<String> = Vec::new();
    let mut rest = line.as_str();
    fn done(word: &mut Option<String>, all: &mut [Words]) {
        if let (Some(word), Some(words)) = (word.take(), all.last_mut()) {
            words.push(word);
        }
    }
    // What was looked for once and is not in the rest, so it is not looked for again.
    let mut missing: Vec<&str> = Vec::new();
    let mut endless: Vec<String> = Vec::new();
    let mut spaced = true;
    while let Some(c) = rest.chars().next() {
        let was_spaced = std::mem::replace(&mut spaced, c.is_whitespace());
        // A line that goes on in the next one. A backtick beside a word closes what it runs.
        let goes_on = rest.strip_prefix("\\\n");
        let goes_on = goes_on.or_else(|| rest.strip_prefix("`\n").filter(|_| was_spaced));
        if let Some(next) = goes_on {
            done(&mut word, &mut all);
            rest = next;
            spaced = true;
            continue;
        }
        // The texts of PowerShell that take many lines.
        let long = [("@'\n", "\n'@"), ("@\"\n", "\n\"@")];
        let long = long.iter().find_map(|(from, to)| {
            let inner = rest.strip_prefix(from)?;
            if missing.contains(to) {
                return None;
            }
            let at = inner.find(to);
            if at.is_none() {
                missing.push(to);
            }
            Some((inner, at?, to.len()))
        });
        if let Some((inner, at, len)) = long {
            word.get_or_insert_default().push_str(&inner[..at]);
            rest = &inner[at + len..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("<<<") {
            done(&mut word, &mut all);
            rest = after;
            continue;
        }
        // `1<<4` moves bits.
        let text = |a: &&str| !a.starts_with(|c: char| c.is_ascii_digit());
        if let Some(after) = rest.strip_prefix("<<").filter(text) {
            let after = after
                .trim_start_matches('-')
                .trim_start_matches([' ', '\t']);
            let len = after
                .find(|c: char| c.is_whitespace() || ";|&()<>".contains(c))
                .unwrap_or(after.len());
            ends.push(after[..len].trim_matches(['\'', '"', '\\']).to_string());
            done(&mut word, &mut all);
            rest = &after[len..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '\'' | '"' => {
                // Without its pair it is a letter like any other.
                let pair = if c == '"' { "\"" } else { "'" };
                let at = (!missing.contains(&pair)).then(|| rest.find(c)).flatten();
                let Some(at) = at else {
                    missing.push(pair);
                    word.get_or_insert_default().push(c);
                    continue;
                };
                word.get_or_insert_default().push_str(&rest[..at]);
                rest = &rest[at + 1..];
            }
            '#' if word.is_none() => rest = &rest[rest.find('\n').unwrap_or(rest.len())..],
            '>' => {
                // `2>` is not a word of the command.
                if word
                    .as_deref()
                    .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                done(&mut word, &mut all);
                rest = rest.trim_start_matches(['>', '|']);
                if let Some(to) = rest.strip_prefix('&') {
                    rest = to.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
                } else if let Some(words) = all.last_mut() {
                    words.push(INTO.into());
                }
            }
            '\n' => {
                done(&mut word, &mut all);
                let runs = all.last().and_then(|w| w.first());
                let runs = runs.is_some_and(|w| RUNNERS.contains(&&*program(w)));
                for end in ends.drain(..).filter(|_| !runs) {
                    let mut at = 0;
                    let mut lines = rest.split_inclusive('\n');
                    let found = !endless.contains(&end)
                        && lines.any(|text| {
                            at += text.len();
                            text.trim() == end
                        });
                    // Without its end it was something else.
                    if found {
                        rest = &rest[at..];
                    } else {
                        endless.push(end);
                    }
                }
                all.push(Vec::new());
            }
            c if ";|&()`".contains(c) => {
                done(&mut word, &mut all);
                all.push(Vec::new());
            }
            c if c.is_whitespace() => done(&mut word, &mut all),
            c => word.get_or_insert_default().push(c),
        }
    }
    done(&mut word, &mut all);
    all.retain(|words| !words.is_empty());
    all
}

/// The files that a line of a shell writes, moves or deletes, as far as its words say.
pub fn written(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    for words in commands(line) {
        found.extend(
            words
                .windows(2)
                .filter(|w| w[0] == INTO)
                .map(|w| w[1].clone()),
        );
        let until = words.iter().position(|w| w == INTO).unwrap_or(words.len());
        let Some((name, words)) = words[..until].split_first() else {
            continue;
        };
        let name = program(name);
        let lower: Words = words.iter().map(|w| w.to_lowercase()).collect();
        // The value of an option of PowerShell or of sed is not a file, unless it says so.
        let copies = ["cp", "copy", "copy-item"].contains(&&*name);
        let (mut named, mut plain) = (Vec::new(), Vec::new());
        for (at, word) in words.iter().enumerate() {
            match at.checked_sub(1).map(|b| &*lower[b]) {
                Some("-destination") => named.push(word.clone()),
                Some("-path" | "-literalpath" | "-filepath") if !copies => named.push(word.clone()),
                Some("-value" | "-encoding" | "-erroraction" | "-itemtype") => {}
                Some("-e" | "-f" | "--expression" | "--file") if name == "sed" => {}
                _ if word.starts_with('-') => {}
                _ => plain.push(word.clone()),
            }
        }
        let has = |options: &[&str]| lower.iter().any(|w| options.contains(&&**w));
        match &*name {
            "rm" | "del" | "mv" | "move" | "touch" | "tee" | "truncate" | "unlink"
            | "remove-item" | "move-item" | "rename-item" | "new-item" => found.extend(plain),
            // Taking a file out of git leaves it where it is.
            "git" if !has(&["--cached"]) => {
                if plain.first().is_some_and(|w| ["rm", "mv"].contains(&&**w)) {
                    found.extend(plain.into_iter().skip(1));
                }
            }
            "sed" => {
                let here = lower.iter().any(|w| {
                    let short = w.len() <= 4 && w.starts_with('-') && !w.starts_with("--");
                    w.starts_with("-i") || w.starts_with("--in-place") || short && w.contains('i')
                });
                // The first word is what to do, unless an option said it.
                let script = !has(&["-e", "-f", "--expression", "--file"]);
                if here {
                    found.extend(plain.into_iter().skip(usize::from(script)));
                }
            }
            _ if copies && named.is_empty() => found.extend(plain.pop()),
            "set-content" | "add-content" | "out-file" | "clear-content" if named.is_empty() => {
                found.extend(plain.into_iter().next());
            }
            _ => {}
        }
        found.extend(named);
    }
    found
}

/// Whether `text` is like `like`, where a star stands for anything.
fn fits(like: &str, text: &str) -> bool {
    let mut parts = like.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

const SHELLS: [&str; 3] = ["Bash", "PowerShell", "Monitor"];
const WRITERS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// The first block that stops this use of a tool, by an agent that works in `root`. `before`
/// gives what a file has now, and is only asked when a text could be new in it.
pub fn stopped_by<'a>(
    blocks: &'a [Block],
    root: &str,
    tool: &str,
    input: &Value,
    before: impl Fn(&str) -> Option<String>,
) -> Option<&'a Block> {
    fn text<'v>(of: &'v Value, key: &str) -> &'v str {
        of[key].as_str().unwrap_or_default()
    }
    if SHELLS.contains(&tool) {
        let line = text(input, "command");
        let files = written(line);
        let mut files = files.iter().flat_map(|f| against_file(blocks, root, f));
        return (against_command(blocks, line).into_iter().next()).or_else(|| files.next());
    }
    if !WRITERS.contains(&tool) {
        return None;
    }
    let path = match text(input, "file_path") {
        "" => text(input, "notebook_path"),
        path => path,
    };
    if let Some(block) = against_file(blocks, root, path).into_iter().next() {
        return Some(block);
    }
    // All the edits of a file count as one, so moving a text is not writing it.
    let (mut old, mut new) = (String::new(), String::new());
    let edits = input["edits"].as_array().map_or(&[][..], Vec::as_slice);
    for edit in edits.iter().chain([input]) {
        old.extend([text(edit, "old_string"), "\n"]);
        new.extend([text(edit, "new_string"), "\n"]);
    }
    let whole = format!("{}\n{}", text(input, "content"), text(input, "new_source"));
    let found = against_text(blocks, &old, &new).into_iter().next();
    found.or_else(|| {
        against_text(blocks, "", &whole).first()?;
        let was = before(path).unwrap_or_default();
        against_text(blocks, &was, &whole).into_iter().next()
    })
}

/// The blocks that a line of a shell goes against.
pub fn against_command<'a>(blocks: &'a [Block], line: &str) -> Vec<&'a Block> {
    let all = commands(line);
    in_force(blocks, What::Command)
        .filter(|b| b.stops_command(&all))
        .collect()
}

/// The same for a file that changes.
pub fn against_file<'a>(blocks: &'a [Block], root: &str, path: &str) -> Vec<&'a Block> {
    in_force(blocks, What::File)
        .filter(|b| b.stops_file(root, path))
        .collect()
}

/// The same for what a file was and what it is now.
pub fn against_text<'a>(blocks: &'a [Block], old: &str, new: &str) -> Vec<&'a Block> {
    in_force(blocks, What::Text)
        .filter(|b| b.stops_text(old, new))
        .collect()
}

/// Reads them one by one, so one that is wrong does not take the others with it.
pub fn read_blocks<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<Block>, D::Error> {
    let all = Vec::<Value>::deserialize(from)?;
    let read = all
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Block>(v).ok());
    Ok(read
        .map(|b| match b.id {
            0 => Block {
                id: crate::new_id(),
                ..b
            },
            _ => b,
        })
        .collect())
}

fn in_force(blocks: &[Block], what: What) -> impl Iterator<Item = &Block> {
    let real = move |b: &&Block| b.on && !b.proposed && b.what == what && b.check().is_ok();
    blocks.iter().filter(real)
}

/// The blocks in words, for an agent that Alibi cannot stop in time.
pub fn as_words(blocks: &[Block]) -> Option<String> {
    let lines: Vec<String> = [What::Command, What::File, What::Text]
        .into_iter()
        .flat_map(|what| in_force(blocks, what))
        .map(|b| {
            let what = match b.what {
                What::Command => "Never run a command with",
                What::File => "Never change",
                What::Text => "Never write",
            };
            let line = format!("- {what} \"{}\". {}", b.has.trim(), b.why.trim());
            line.trim_end().to_string()
        })
        .collect();
    (!lines.is_empty()).then(|| format!("Blocked by the user:\n{}", lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn block(what: What, has: &str) -> Block {
        Block {
            id: 1,
            what,
            has: has.into(),
            why: "Ask first.".into(),
            on: true,
            proposed: false,
        }
    }

    #[test]
    fn a_command_is_stopped_however_it_is_written() {
        let stops = |has: &str, command: &str| {
            let all = [block(What::Command, has)];
            stopped_by(
                &all,
                r"C:\dev\shop",
                "Bash",
                &json!({ "command": command }),
                |_| None,
            )
            .is_some()
        };
        for command in [
            "git push --force",
            "git push origin main --force",
            "cd app && GIT  push   --FORCE",
            "echo hi; (git push \"--force\")",
            "git -C app push --force",
            "ls\ngit push --force",
        ] {
            assert!(stops("git push --force", command), "{command}");
        }
        for command in [
            "git push",
            "git push --force-with-lease",
            "git push && node build.js --force",
            "git commit -m \"never git push --force\"",
            "",
        ] {
            assert!(!stops("git push --force", command), "{command}");
        }
        let same = [
            ("git push --force", "git push \\\n --force origin main"),
            ("git push --force", "git push `\n --force"),
            ("git push --force", "# don't lose work\ngit push --force"),
            (
                "git push --force",
                "git commit -m @'\nDon't break\n'@; git push --force",
            ),
            ("git push --force", "git push -f"),
            ("git push --force", "C:\\Git\\git.exe push --force 2>&1"),
            (
                "git push --force",
                "powershell -Command \"git push --force\"",
            ),
            ("git push --force", "CI=1 sudo git push --force"),
            ("git push --force", "cat <<EOF\nhi\nEOF\ngit push --force"),
            ("git push --force", "bash <<EOF\ngit push --force\nEOF"),
            (
                "git commit --amend --no-verify",
                "git commit --no-verify --amend",
            ),
            ("git push origin --force", "git push --force origin"),
            ("rm -r*", "rm -fr build"),
            ("rm -r*", "ls | xargs rm -r"),
            ("rm -r*", "rm -Recurse build"),
            ("rm -rf", "rm -fr build"),
            ("rm -rf", "rm -r -f build"),
            ("rm -rf", "rm -rfv build"),
            ("rm -rf", "rm -Recurse -Force build"),
            ("git push -f", "git push --force"),
            ("wrangler deploy", "npx wrangler deploy"),
            ("prisma migrate reset", "pnpm exec prisma migrate reset"),
            ("rm -r*", "find . -name dist -exec rm -rf {} +"),
            ("rm -r*", "ls | xargs -n 1 rm -rf"),
            ("git push --force", "timeout 60 git push --force"),
            ("apt remove", "sudo -u root apt remove x"),
            (
                "git push --force",
                "Get-Item x | ForEach-Object { git push --force }",
            ),
            (
                "git push --force",
                "cat > R.md <<'EOF'\n```\nhi\n```\nEOF\ngit push --force",
            ),
            ("git push --force", "grep a <<< \"$x\"\ngit push --force"),
            (
                "git push --force",
                "x=`git rev-parse HEAD`\ngit push --force",
            ),
            ("git push --force", "echo $((1<<4))\ngit push --force"),
            ("git push --force", "sudo bash -c 'git push --force'"),
            ("git push --force", "cmd //c \"git push --force\""),
            ("pnpm publish", "pnpm --filter app publish"),
            ("gh pr merge", "gh -R a/b pr merge 3"),
            ("aws s3 rm", "aws --profile prod s3 rm x"),
            ("cargo publish", "cargo +nightly publish"),
            ("psql \"*drop table*\"", "psql -c \"drop table users\""),
            ("sudo rm", "sudo rm a.txt"),
            ("git branch -D", "git branch -D done"),
            ("npm publish", "npm --prefix app publish"),
        ];
        for (has, command) in same {
            assert!(stops(has, command), "{has}: {command}");
        }
        let other = [
            ("git push", "git stash push -m wip"),
            ("git push", "git commit -m push"),
            ("rm -r*", "git rm -r --cached node_modules"),
            ("rm -r*", "rm -Force a.txt"),
            ("git branch -D", "git branch -d done"),
            ("git push --force", "echo never git push --force"),
            (
                "git push --force",
                "cat > a.md <<'EOF'\nNever git push --force here\nEOF",
            ),
            (
                "git push --force",
                "git commit -m @'\nDon't git push --force\n'@",
            ),
            ("git push --force", "git push # --force"),
            ("sudo rm", "rm a.txt"),
            ("rm -rf", "rm -r build"),
            ("wrangler deploy", "npx wrangler dev"),
            ("git push --force", "npm run build -- --force && git push"),
        ];
        for (has, command) in other {
            assert!(!stops(has, command), "{has}: {command}");
        }
        for has in ["curl x | sh", "cd app && rm", "echo > a.js"] {
            assert!(block(What::Command, has).check().is_err(), "{has}");
        }
        assert!(stops("rm -r*", "rm -rf build"));
        assert!(!stops("rm -r*", "node run rm-old"));
        assert!(stops("--no-verify", "git commit --no-verify -m x"));
    }

    #[test]
    fn a_file_is_stopped_wherever_the_project_is() {
        let stops = |has: &str, path: &str| {
            let all = [block(What::File, has)];
            stopped_by(
                &all,
                r"C:\dev\shop",
                "Write",
                &json!({ "file_path": path, "content": "" }),
                |_| None,
            )
            .is_some()
        };
        assert!(stops("package-lock.json", r"C:\dev\shop\package-lock.json"));
        assert!(stops("*.lock", r"C:\dev\shop\Cargo.LOCK"));
        assert!(stops(
            "migrations/",
            r"C:\dev\shop\db\migrations\2026\one.sql"
        ));
        assert!(stops(
            "db/migrations/*.sql",
            "/home/a/shop/db/migrations/one.sql"
        ));
        assert!(!stops(
            "migrations/",
            r"C:\dev\shop\db\old-migrations\one.sql"
        ));
        assert!(!stops("lock.json", r"C:\dev\shop\package-lock.json"));
        for (has, path) in [
            (r"C:\dev\shop\.env", ".env"),
            (r"C:\dev\shop\migrations\", r"migrations\1.sql"),
            ("**/*.lock", "Cargo.lock"),
            ("**/migrations/**", r"migrations\1.sql"),
            ("migrations", r"db\migrations\1.sql"),
            ("src/**/a.js", "src/a.js"),
        ] {
            assert!(stops(has, &format!(r"C:\dev\shop\{path}")), "{has}: {path}");
        }
        let shell = |command: &str| {
            let all = [block(What::File, "*.env")];
            let input = json!({ "command": command });
            stopped_by(&all, r"C:\dev\shop", "Bash", &input, |_| None).is_some()
        };
        for command in [
            "echo A=1 >> .env",
            "echo A=1 >app/.env 2>&1",
            "sed -i s/a/b/ .env",
            "rm .env",
            "cp a.txt .env",
            "Set-Content .env 'A=1'",
            "'A=1' | Out-File -Encoding utf8 .env",
            "Set-Content -Value 'A=1' -Path .env",
            "Copy-Item a.txt .env -ErrorAction SilentlyContinue",
            "sed -Ei 's/a/b/' .env",
            "sed -i -e 's/a/b/' .env",
            "git rm .env",
        ] {
            assert!(shell(command), "{command}");
        }
        for command in [
            "cat .env",
            "cp .env a.txt",
            "sed s/a/b/ .env",
            "echo .env",
            "sed -i 's/.env/.env.local/' README.md",
            "sed -i 's/x/a.env' README.md",
            "grep \">\" .env",
            "git rm --cached .env",
        ] {
            assert!(!shell(command), "{command}");
        }
        // A project can be called like a folder that is blocked.
        assert!(
            against_file(
                &[block(What::File, "shop/")],
                r"C:\dev\shop",
                r"c:\dev\shop\a.js"
            )
            .is_empty()
        );
        let all = [block(What::File, "*.ipynb")];
        let book = json!({ "notebook_path": "a/b.ipynb", "new_source": "x" });
        assert!(stopped_by(&all, r"C:\dev\shop", "NotebookEdit", &book, |_| None).is_some());
        // Reading it is fine.
        assert!(
            stopped_by(
                &all,
                r"C:\dev\shop",
                "Read",
                &json!({ "file_path": "a/b.ipynb" }),
                |_| None
            )
            .is_none()
        );
    }

    #[test]
    fn only_what_is_new_in_a_file_counts() {
        let all = [block(What::Text, "it.only(")];
        let stops = |tool: &str, input: Value| {
            stopped_by(&all, r"C:\dev\shop", tool, &input, |_| None).is_some()
        };
        assert!(stops("Write", json!({ "content": "it.only('a')" })));
        let to =
            |old: &str, new: &str| stops("Edit", json!({ "old_string": old, "new_string": new }));
        assert!(to("it('a')", "it.only('a')"));
        assert!(!to("it.only('a')", "it('a')"));
        assert!(!to("it.only('a')", "it.only('a', 5)"));
        let many = json!({ "edits": [{ "old_string": "", "new_string": "x" },
                                     { "old_string": "", "new_string": "it.only(" }] });
        assert!(stops("MultiEdit", many));
        let moved = json!({ "edits": [{ "old_string": "it.only(", "new_string": "" },
                                      { "old_string": "", "new_string": "it.only(" }] });
        assert!(!stops("MultiEdit", moved));
        let whole = json!({ "file_path": "a.js", "content": "it.only('a')" });
        let had = |_: &str| Some("it.only('b')".to_string());
        assert!(stopped_by(&all, "", "Write", &whole, had).is_none());
    }

    #[test]
    fn one_that_is_off_proposed_or_too_short_stops_nothing() {
        let input = json!({ "command": "git push --force" });
        let good = block(What::Command, "git push");
        let off = Block {
            on: false,
            ..good.clone()
        };
        let proposed = Block {
            proposed: true,
            ..good.clone()
        };
        for bad in [
            off,
            proposed,
            block(What::Command, "*"),
            block(What::Command, "-f"),
        ] {
            let all = [bad];
            assert!(
                stopped_by(&all, r"C:\dev\shop", "Bash", &input, |_| None).is_none(),
                "{all:?}"
            );
            assert_eq!(as_words(&all), None);
        }
        let all = [good];
        assert!(stopped_by(&all, r"C:\dev\shop", "Bash", &input, |_| None).is_some());
        assert!(as_words(&all).unwrap().contains("git push"));
        assert!(all[0].says().contains("Ask first."));
    }

    #[test]
    fn a_strange_line_ends_soon() {
        let all = [block(What::Command, "git push")];
        for line in ["sudo ", "@'\n", "a '\"", "<<A\n", "a=1 ", "`\n"] {
            let began = std::time::Instant::now();
            assert!(against_command(&all, &line.repeat(20_000)).is_empty());
            assert!(began.elapsed().as_secs() < 5, "{line:?}");
        }
    }
}
