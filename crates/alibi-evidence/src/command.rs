//! Which commands check something, and what their output says.

use std::sync::LazyLock;

use regex::Regex;

use crate::redact::{HIDDEN, redact};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub claim: String,
    /// The command without pipes and redirections, with the folders and variables it needs.
    pub subject: String,
    /// `subject` without the folders.
    pub command: String,
    /// Every `cd` before it, as written.
    pub folders: Vec<String>,
    /// What follows the program's name.
    pub args: Vec<String>,
    /// Nothing else runs after it.
    pub is_last: bool,
    /// False when the shell can report success even if the check failed or never ran.
    pub exit_code_is_reliable: bool,
}

/// What separates one part of a command line from the next.
#[derive(Clone, Copy, PartialEq)]
enum Joint {
    And,
    Or,
    Pipe,
    Then,
    End,
}

/// A command line taken apart.
struct Line {
    /// Each part as words, with what follows it.
    parts: Vec<(Vec<String>, Joint)>,
    /// Some of it runs inside `$(...)`, which swallows exit codes.
    nested: bool,
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// The word that ends a here-document, right after its `<<`.
fn heredoc_end(chars: &mut Chars) -> Option<String> {
    while chars
        .next_if(|c| matches!(c, '-' | ' ' | '"' | '\''))
        .is_some()
    {}
    let mut end = String::new();
    while let Some(c) = chars.next_if(|c| c.is_alphanumeric() || *c == '_') {
        end.push(c);
    }
    chars.next_if(|c| matches!(c, '"' | '\''));
    (!end.is_empty()).then_some(end)
}

fn skip_heredoc(chars: &mut Chars, end: &str) {
    let mut line = String::new();
    for c in chars.by_ref() {
        if c != '\n' {
            line.push(c);
        } else if line.trim() == end {
            break;
        } else {
            line.clear();
        }
    }
}

/// `npm test;` ends like `npm test`; `npm test &` does not.
fn ends_plainly(command: &str) -> bool {
    let end = command.trim_end();
    end.ends_with(';') || (end.len() < command.len() && !end.ends_with(['&', '|']))
}

/// Quotes are respected; here-documents and comments are dropped.
fn split(command: &str) -> Line {
    let mut parts = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    // How many `$(` are open inside double quotes.
    let mut depth = 0u32;
    let mut nested = false;
    let mut until: Option<String> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            word.push(c);
            match c {
                '\\' if q == '"' => word.extend(chars.next()),
                '$' if q == '"' && chars.next_if_eq(&'(').is_some() => {
                    word.push('(');
                    depth += 1;
                }
                '(' if depth > 0 => depth += 1,
                ')' if depth > 0 => depth -= 1,
                '<' if depth > 0 && chars.next_if_eq(&'<').is_some() => {
                    if let Some(end) = heredoc_end(&mut chars) {
                        while chars.next_if(|c| *c != '\n').is_some() {}
                        chars.next();
                        skip_heredoc(&mut chars, &end);
                    }
                }
                c if c == q && depth == 0 => quote = None,
                _ => {}
            }
            continue;
        }
        nested |= c == '`' || (matches!(c, '$' | '<') && chars.peek() == Some(&'('));
        let joint = match c {
            '"' | '\'' => {
                quote = Some(c);
                word.push(c);
                continue;
            }
            '\\' if chars.next_if_eq(&'\n').is_some() => continue,
            '\\' => {
                word.push(c);
                word.extend(chars.next_if(|c| " \"'\\;&|<>#$`()".contains(*c)));
                continue;
            }
            '&' if chars.next_if_eq(&'&').is_some() => Joint::And,
            // `2>&1` and `&>file` are redirections.
            '&' if word.ends_with('>') || chars.peek() == Some(&'>') => {
                word.push(c);
                continue;
            }
            '&' => Joint::Then,
            '|' if chars.next_if_eq(&'|').is_some() => Joint::Or,
            '|' => Joint::Pipe,
            ';' | '\n' => Joint::Then,
            '#' if word.is_empty() => {
                while chars.next_if(|c| *c != '\n').is_some() {}
                continue;
            }
            '<' if chars.next_if_eq(&'<').is_some() => {
                until = heredoc_end(&mut chars);
                continue;
            }
            c if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                continue;
            }
            c => {
                word.push(c);
                continue;
            }
        };
        if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if !words.is_empty() {
            parts.push((std::mem::take(&mut words), joint));
        }
        if c == '\n'
            && let Some(end) = until.take()
        {
            skip_heredoc(&mut chars, &end);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    if !words.is_empty() {
        parts.push((words, Joint::End));
    } else if ends_plainly(command)
        && let Some((_, joint)) = parts.last_mut()
    {
        *joint = Joint::End;
    }
    Line { parts, nested }
}

/// `NAME=value`, also `$env:NAME=value`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || "_:$".contains(c))
    })
}

/// The variables set only for this command.
fn variables(words: &[String]) -> Vec<&str> {
    words
        .iter()
        .map(|w| w.trim_start_matches(['(', '{']))
        .take_while(|w| is_assignment(w) || matches!(*w, "" | "time" | "env" | "command" | "then"))
        .filter(|w| is_assignment(w))
        .collect()
}

/// The words without variables, redirections, grouping and `time`.
fn clean(words: &[String]) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for word in words {
        let mut word = word.as_str();
        if std::mem::take(&mut skip) {
            continue;
        }
        if out.is_empty() {
            word = word.trim_start_matches(['(', '{']);
            if word.is_empty()
                || is_assignment(word)
                || matches!(word, "time" | "env" | "command" | "then")
            {
                continue;
            }
        }
        // `>file`, `2>&1`, or `>` with the file in the next word.
        if let Some(at) = word.find('>')
            && word[..at].chars().all(|c| c.is_ascii_digit() || c == '&')
        {
            skip = word[at..].trim_start_matches('>').is_empty();
            continue;
        }
        if word.starts_with('<') {
            skip = word == "<";
            continue;
        }
        if !word.starts_with(['"', '\'']) && !word.contains('(') {
            word = word.trim_end_matches([')', '}']);
        }
        if !word.is_empty() {
            out.push(word);
        }
    }
    out
}

const TESTS: (u8, &str) = (0, "Tests pass");
const BUILD: (u8, &str) = (1, "Build succeeds");
const TYPES: (u8, &str) = (2, "Types check");
const LINT: (u8, &str) = (3, "Lint is clean");
const FORMAT: (u8, &str) = (4, "Code is formatted");

/// What a script's name may add and still only check.
const PARTS: &[&str] = &[
    "a11y",
    "all",
    "api",
    "app",
    "backend",
    "ci",
    "client",
    "core",
    "cov",
    "coverage",
    "css",
    "e2e",
    "fast",
    "frontend",
    "go",
    "int",
    "integration",
    "js",
    "once",
    "py",
    "run",
    "rust",
    "server",
    "smoke",
    "ts",
    "types",
    "ui",
    "unit",
    "web",
];

/// The program name without its folder or `.exe`.
fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let lower = name.trim_matches(['"', '\'']).to_ascii_lowercase();
    for ending in [".exe", ".cmd", ".bat"] {
        if let Some(stem) = lower.strip_suffix(ending) {
            return stem.to_string();
        }
    }
    lower
}

fn kind(words: &[&str]) -> Option<(u8, &'static str)> {
    let (first, rest) = words.split_first()?;
    let has = |flag: &str| rest.contains(&flag);
    // They only print something, or succeed whatever they find.
    let checks_nothing = [
        "-h",
        "-V",
        "--help",
        "--version",
        "--collect-only",
        "--co",
        "--fixtures",
        "--setup-plan",
        "--setup-only",
        "--list",
        "--listTests",
        "--showConfig",
        "--print-config",
        "--init",
        "--dry-run",
        "--just-print",
        "--recon",
        "--exit-zero",
        "--fix-only",
        "--if-present",
        "--clean",
        "-Dmaven.test.failure.ignore=true",
    ];
    if checks_nothing.iter().any(|f| has(f)) {
        return None;
    }
    // The first argument that is not a flag or a toolchain such as `+nightly`.
    let at = rest.iter().position(|w| !w.starts_with(['-', '+']));
    let sub = at.map_or("", |i| rest[i]);
    let after = at.map_or(&[][..], |i| &rest[i..]);
    // `test:unit` is a check; `lint:fix` and `build:publish` do more than check.
    let script = |name: &str| {
        let mut words = name.split([':', '-']);
        let first = words.next()?;
        if !words.all(|w| PARTS.contains(&w)) {
            return None;
        }
        match first {
            "test" | "tests" | "t" => Some(TESTS),
            "build" => Some(BUILD),
            "lint" => Some(LINT),
            "typecheck" | "tsc" => Some(TYPES),
            _ => None,
        }
    };
    let script = |name: &str| match name {
        "type-check" => Some(TYPES),
        name => script(name),
    };
    match program(first).as_str() {
        "cargo" => match sub {
            "test" | "nextest" if has("--no-run") => Some(BUILD),
            "test" | "nextest" => Some(TESTS),
            "build" => Some(BUILD),
            "check" => Some(TYPES),
            "clippy" => Some(LINT),
            "fmt" if has("--check") => Some(FORMAT),
            _ => None,
        },
        "npm" | "pnpm" | "yarn" | "bun" => {
            // `--prefix web` and `-C web` take a value.
            let mut args = rest;
            while let Some((flag, tail)) = args.split_first().filter(|(w, _)| w.starts_with('-')) {
                let valued = matches!(
                    *flag,
                    "--prefix" | "--filter" | "-C" | "-F" | "-w" | "--workspace" | "--cwd"
                );
                args = tail.get(usize::from(valued)..).unwrap_or_default();
            }
            let (word, tail) = args.split_first()?;
            match *word {
                "run" | "run-script" => {
                    let mut tail = tail;
                    while let Some((flag, more)) =
                        tail.split_first().filter(|(w, _)| w.starts_with('-'))
                    {
                        let valued = matches!(*flag, "-w" | "--workspace" | "--prefix");
                        tail = more.get(usize::from(valued)..).unwrap_or_default();
                    }
                    script(tail.first()?)
                }
                "workspace" => script(tail.iter().skip(1).find(|w| **w != "run")?),
                "exec" | "dlx" | "x" => kind(tail.strip_prefix(&["--"]).unwrap_or(tail)),
                _ => script(word).or_else(|| kind(args)),
            }
        }
        "npx" | "bunx" | "uvx" => {
            // `-p typescript tsc`: the package comes before the program.
            let mut tail = rest;
            while let Some((flag, more)) = tail.split_first().filter(|(w, _)| w.starts_with('-')) {
                let valued = matches!(*flag, "-p" | "--package" | "--from");
                tail = more.get(usize::from(valued)..).unwrap_or_default();
            }
            kind(tail)
        }
        "cross-env" => {
            let at = rest.iter().position(|w| !is_assignment(w))?;
            kind(&rest[at..])
        }
        "turbo" => script(if sub == "run" { after.get(1)? } else { sub }),
        // `timeout 60 cargo test`: it fails when the time runs out.
        "timeout" => kind(after.get(1..)?),
        "uv" | "poetry" | "pipenv" if sub == "run" => {
            let tail = &after[1..];
            let start = tail.iter().position(|w| !w.starts_with('-'))?;
            kind(&tail[start..])
        }
        "python" | "python3" | "py" => {
            let at = rest.iter().position(|w| *w == "-m")?;
            kind(&rest[at + 1..])
        }
        "vitest" | "jest" | "pytest" | "unittest" => Some(TESTS),
        "phpunit" | "rspec" | "ctest" => Some(TESTS),
        "node" if has("--test") => Some(TESTS),
        "deno" | "mix" | "swift" | "zig" | "flutter" if sub == "test" => Some(TESTS),
        "make" | "just" if has("-n") || has("-q") || has("-i") => None,
        "make" | "just" => script(sub),
        "mvn" | "mvnw" | "gradle" | "gradlew"
            if has("-x")
                || has("-m")
                || has("--exclude-task")
                || has("-fn")
                || rest.iter().any(|w| {
                    w.starts_with("-DskipTests") || w.starts_with("-Dmaven.test.skip")
                }) =>
        {
            None
        }
        // `clean test`, `:app:test`.
        "mvn" | "mvnw" | "gradle" | "gradlew" => rest
            .iter()
            .filter(|w| !w.starts_with('-'))
            .any(|w| matches!(w.rsplit(':').next(), Some("test" | "verify" | "check")))
            .then_some(TESTS),
        "playwright" => (sub == "test").then_some(TESTS),
        "ruff" => match sub {
            "check" => Some(LINT),
            "format" if has("--check") => Some(FORMAT),
            _ => None,
        },
        "tsc" | "eslint" if has("-v") => None,
        "mypy" | "pyright" | "tsc" | "vue-tsc" => Some(TYPES),
        "prettier" | "black" => has("--check").then_some(FORMAT),
        "eslint" => Some(LINT),
        "go" => match sub {
            "test" => Some(TESTS),
            "vet" => Some(LINT),
            "build" => Some(BUILD),
            _ => None,
        },
        "dotnet" => match sub {
            "test" => Some(TESTS),
            "build" => Some(BUILD),
            _ => None,
        },
        _ => None,
    }
}

/// Every check in the command line, in order.
pub fn checks_of(command: &str) -> Vec<Check> {
    ranked(command)
        .into_iter()
        .map(|(_, check)| check)
        .collect()
}

/// The check that says the most, when a line holds several: tests before build, types,
/// lint and format.
pub fn check_of(command: &str) -> Option<Check> {
    ranked(command)
        .into_iter()
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, check)| check)
}

/// `set -o pipefail` and its short forms. `None` when the part says nothing about it.
fn sets_pipefail(words: &[&str]) -> Option<bool> {
    let at = words.iter().position(|w| *w == "pipefail")?;
    let flag = words.get(at.checked_sub(1)?)?;
    (words[0] == "set" && flag.ends_with('o')).then(|| flag.starts_with('-'))
}

/// Git commands that change what the files are, perhaps only while the check runs.
fn swaps_files(words: &[&str]) -> bool {
    const SWAPS: &[&str] = &[
        "stash", "checkout", "switch", "restore", "reset", "apply", "revert", "bisect",
    ];
    words.first().is_some_and(|w| program(w) == "git") && words.iter().any(|w| SWAPS.contains(w))
}

fn ranked(command: &str) -> Vec<(u8, Check)> {
    let Line { parts, nested } = split(command);
    let mut pipefail = false;
    let mut found = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    // What came first and changes what the check does.
    let mut before: Vec<String> = Vec::new();
    let mut setup: Vec<String> = Vec::new();
    let mut swapped = false;
    for (i, (raw, _)) in parts.iter().enumerate() {
        let words = clean(raw);
        match words.first() {
            None => {
                let set: Vec<_> = variables(raw).into_iter().map(String::from).collect();
                setup.extend(set.iter().cloned());
                before.extend(set);
                continue;
            }
            Some(&("cd" | "pushd" | "Set-Location")) => {
                folders.push(words[1..].join(" "));
                before.push(words.join(" "));
                continue;
            }
            Some(&"set") => {
                pipefail = sets_pipefail(&words).unwrap_or(pipefail);
                continue;
            }
            Some(&("export" | "unset" | "source" | "." | "alias" | "conda" | "nvm" | "popd")) => {
                setup.push(words.join(" "));
                before.push(words.join(" "));
                continue;
            }
            Some(first) if first.starts_with("$env:") => {
                setup.push(words.join(" "));
                before.push(words.join(" "));
                continue;
            }
            _ => swapped |= swaps_files(&words),
        }
        let Some((rank, claim)) = kind(&words) else {
            continue;
        };
        // A check after `||` may never run.
        let skippable = parts[..i].iter().any(|(_, joint)| *joint == Joint::Or);
        // Only `&&` hands a failure on to the end of the line.
        let lost = parts[i..].iter().any(|(_, joint)| match joint {
            Joint::And | Joint::End => false,
            Joint::Pipe => !pipefail,
            Joint::Or | Joint::Then => true,
        });
        let negated = raw.first().is_some_and(|w| w == "!");
        let own = variables(raw).into_iter().chain(words.iter().copied());
        let own = own.collect::<Vec<_>>().join(" ");
        let with = |first: &[String]| [first, std::slice::from_ref(&own)].concat().join(" && ");
        found.push((
            rank,
            Check {
                claim: claim.into(),
                subject: with(&before),
                command: with(&setup),
                folders: folders.clone(),
                args: words[1..].iter().map(|w| w.to_string()).collect(),
                is_last: i + 1 == parts.len(),
                exit_code_is_reliable: !(skippable || lost || negated || nested || swapped),
            },
        ));
    }
    found
}

/// Whether running a saved subject again does the same and nothing else: only folders and
/// checks, with nothing left out and nothing for the shell to work out.
pub fn can_rerun(subject: &str) -> bool {
    let Line { parts, nested } = split(subject);
    let enters = |words: &[&str]| words.first() == Some(&"cd");
    let checks = |words: &[&str]| kind(words).is_some();
    !nested
        && !subject.contains(['$', '`', '\n'])
        && !subject.contains(HIDDEN)
        && parts
            .iter()
            .all(|(_, joint)| matches!(joint, Joint::And | Joint::End))
        && parts
            .iter()
            .map(|(raw, _)| clean(raw))
            .all(|w| enters(&w) || checks(&w))
        && parts.last().is_some_and(|(raw, _)| checks(&clean(raw)))
}

fn regex(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static ANSI: LazyLock<Option<Regex>> = LazyLock::new(|| regex(r"\x1b\[[0-9;?]*[A-Za-z]"));

/// Sum of the first group over every match.
fn sum(pattern: &str, text: &str) -> Option<u64> {
    let found: Vec<u64> = regex(pattern)?
        .captures_iter(text)
        .filter_map(|c| c[1].parse().ok())
        .collect();
    (!found.is_empty()).then(|| found.iter().sum())
}

fn count(pattern: &str, text: &str) -> u64 {
    regex(pattern).map_or(0, |r| r.find_iter(text).count() as u64)
}

fn first(pattern: &str, text: &str) -> Option<String> {
    Some(regex(pattern)?.captures(text)?[1].to_string())
}

fn tally(passed: Option<u64>, failed: Option<u64>) -> Option<String> {
    if passed.is_none() && failed.is_none() {
        return None;
    }
    let mut out = format!("{} passed", passed.unwrap_or(0));
    if let Some(failed) = failed.filter(|n| *n > 0) {
        out += &format!(", {failed} failed");
    }
    Some(out)
}

fn plural(n: u64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn outcome(text: &str) -> Option<String> {
    // cargo test, one line per test binary.
    if let Some(passed) = sum(r"(?m)^test result: \w+\. (\d+) passed; ", text) {
        let failed = sum(r"(?m)^test result: .*?(\d+) failed", text);
        return tally(Some(passed), failed);
    }
    // jest `Tests:  1 failed, 42 passed`, vitest `Tests  1 failed | 42 passed (43)`.
    if let Some(line) = first(r"(?m)^\s*Tests:?\s+(\d+ .*)$", text) {
        return tally(sum(r"(\d+) passed", &line), sum(r"(\d+) failed", &line));
    }
    // node --test.
    if let Some(passed) = sum(r"(?m)^(?:#|ℹ) pass (\d+)$", text) {
        return tally(Some(passed), sum(r"(?m)^(?:#|ℹ) fail (\d+)$", text));
    }
    // dotnet test.
    if let Some(passed) = sum(
        r"(?:Passed|Failed)!\s+-\s+Failed:\s+\d+, Passed:\s+(\d+)",
        text,
    ) {
        return tally(Some(passed), sum(r"!\s+-\s+Failed:\s+(\d+)", text));
    }
    // pytest's last line.
    if let Some(line) = first(
        r"(?m)^(?:=+ )?(\d+ (?:passed|failed|errors?)\b.* in [\d.]+s.*)$",
        text,
    ) {
        let failed = sum(r"(\d+) (?:failed|errors?)", &line);
        return tally(sum(r"(\d+) passed", &line), failed);
    }
    // python -m unittest.
    if let Some(ran) = sum(r"(?m)^Ran (\d+) tests? in ", text) {
        let bad = sum(r"(?:failures|errors)=(\d+)", text).unwrap_or(0);
        let skipped = sum(r"skipped=(\d+)", text).unwrap_or(0);
        return tally(Some(ran.saturating_sub(bad + skipped)), Some(bad));
    }
    // playwright's totals.
    let passed = sum(r"(?m)^\s+(\d+) passed \(", text);
    let failed = sum(r"(?m)^\s+(\d+) failed\s*$", text);
    if passed.is_some() || failed.is_some() {
        return tally(passed, failed);
    }
    // go test, per package.
    let ok = count(r"(?m)^ok\s+\S+\s+(?:[\d.]+s|\(cached\))", text)
        .saturating_sub(count(r"(?m)^ok\s+.*\[no tests to run\]", text));
    let bad = count(r"(?m)^FAIL\s+\S+", text);
    if ok + bad > 0 {
        let mut out = format!("{} ok", plural(ok, "package"));
        if bad > 0 {
            out += &format!(", {bad} failed");
        }
        return Some(out);
    }
    // eslint, ruff, mypy, tsc, cargo and clippy.
    if let Some(found) = first(r"(\d+ problems? \([^)]*\))", text)
        .or_else(|| first(r"(?m)^Found (\d+ errors?)\b", text))
    {
        return Some(found);
    }
    if count(
        r"(?m)^(?:All checks passed!|Success: no issues found)",
        text,
    ) > 0
    {
        return Some("no issues".into());
    }
    let errors = count(r"error TS\d+:", text);
    if errors > 0 {
        return Some(plural(errors, "error"));
    }
    // cargo's closing lines repeat what was already counted.
    let errors = count(r"(?m)^error(?:\[E\d+\])?: ", text).saturating_sub(count(
        r"(?m)^error: (?:could not compile|test failed|\d+ target)",
        text,
    ));
    let warnings = count(r"(?m)^warning: ", text)
        .saturating_sub(count(r"(?m)^warning: .*generated \d+ warning", text));
    match (errors, warnings) {
        (0, 0) => None,
        (0, w) => Some(plural(w, "warning")),
        (e, 0) => Some(plural(e, "error")),
        (e, w) => Some(format!("{}, {}", plural(e, "error"), plural(w, "warning"))),
    }
}

fn plain(output: &str) -> String {
    let text = match ANSI.as_ref() {
        Some(ansi) => ansi.replace_all(output, ""),
        None => output.into(),
    };
    text.replace('\r', "")
}

/// Runners whose output is known, so a pass without a count is no pass.
fn counts_tests(check: &Check) -> bool {
    const KNOWN: &[&str] = &[
        "cargo test",
        "cargo nextest",
        "vitest",
        "jest",
        "pytest",
        "unittest",
        "go test",
        "node --test",
        "dotnet test",
        "playwright",
    ];
    let own = check.command.rsplit(" && ").next().unwrap_or_default();
    KNOWN.iter().any(|name| own.contains(name))
}

/// Whether the output shows at least one test that passed. A script may use a runner Alibi does
/// not know: then only an output that says nothing ran is refused.
pub fn some_test_passed(check: &Check, output: &str) -> bool {
    const NOTHING: &str = r"(?im)no tests? (?:files? )?(?:found|to run|ran|were)|\[no test files\]|collected 0 items|^=*\s*\d+ skipped in ";
    let text = plain(output);
    let counted = outcome(&text).filter(|o| o.contains(" passed") || o.contains(" ok"));
    match counted {
        Some(counted) => !counted.starts_with("0 "),
        None => !counts_tests(check) && count(NOTHING, &text) == 0,
    }
}

/// The counts say that all is well, so a failing exit code came from something else.
pub fn all_tests_passed(output: &str) -> bool {
    outcome(&plain(output))
        .is_some_and(|o| o.contains(" passed") && !o.starts_with("0 ") && !o.contains("failed"))
}

/// The usual ways to say what Alibi checks by itself, so both land on one claim.
pub fn usual_claim(text: &str) -> &str {
    let plain = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    let plain = plain
        .strip_prefix("all ")
        .or(plain.strip_prefix("the "))
        .unwrap_or(&plain);
    match plain {
        "tests pass" | "tests are passing" | "tests passing" | "tests passed" => TESTS.1,
        "build succeeds" | "build passes" | "build succeeded" | "project builds" => BUILD.1,
        "types check" | "type check passes" | "typecheck passes" => TYPES.1,
        "lint is clean" | "lint passes" | "linter is clean" => LINT.1,
        "code is formatted" => FORMAT.1,
        _ => text,
    }
}

/// One line about a finished command: `npm test: 42 passed, 1 failed`.
pub fn summarise(command: &str, output: &str, exit_code: Option<i32>) -> String {
    let name = match check_of(command) {
        // The folder change is noise on a summary line.
        Some(check) => check
            .subject
            .rsplit(" && ")
            .next()
            .unwrap_or("")
            .to_string(),
        None => command.trim().lines().next().unwrap_or("").to_string(),
    };
    let mut name = redact(&name);
    if name.chars().count() > 80 {
        name = name.chars().take(77).chain("...".chars()).collect();
    }
    let text = plain(output);
    let exit = exit_code.map_or("no exit code".into(), |code| format!("exit {code}"));
    match outcome(&text) {
        // Counts alone would hide that something else went wrong.
        Some(found) if exit_code != Some(0) && !found.contains("failed") => {
            format!("{name}: {found}, {exit}")
        }
        Some(found) => format!("{name}: {found}"),
        None => format!("{name}: {exit}"),
    }
}
