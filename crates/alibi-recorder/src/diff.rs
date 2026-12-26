use std::fmt::Write;

use similar::{ChangeTag, TextDiff};

use crate::Diff;

pub fn add(out: &mut Diff, path: &str, before: Option<&[u8]>, after: &[u8]) {
    out.files += 1;
    let _ = writeln!(out.text, "diff --git a/{path} b/{path}");
    if before.is_some_and(|b| b.contains(&0)) || after.contains(&0) {
        out.text.push_str("Binary file changed\n");
        return;
    }
    // Windows and Unix line endings differ often and never matter here.
    let plain = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    let (before, after) = (plain(before.unwrap_or_default()), plain(after));
    let diff = TextDiff::from_lines(&before, &after);
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Insert => out.added += 1,
            ChangeTag::Delete => out.removed += 1,
            ChangeTag::Equal => {}
        }
    }
    let _ = write!(
        out.text,
        "{}",
        diff.unified_diff().missing_newline_hint(false)
    );
}

/// The file a line of a change starts, if it starts one. Its name is there twice, and can have
/// anything inside.
pub fn file_in(line: &str) -> Option<&str> {
    let names = line.strip_prefix("diff --git a/")?;
    names.get(..names.len().checked_sub(3)? / 2)
}

/// `src/cart.test.ts`, `tests/cart.rs`, `test_cart.py`, `CartTest.java`.
fn is_test(path: &str) -> bool {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = name.split('.').next().unwrap_or(name);
    folders
        .split('/')
        .any(|f| matches!(f, "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || stem.starts_with("test_")
        || ["_test", "_spec", "Test", "Tests"]
            .iter()
            .any(|end| stem.ends_with(end))
}

impl Diff {
    /// Tests that lost or changed lines. A new test, or a new line in one, only asks for more;
    /// these may ask for less, so a pass means less until somebody reads them.
    pub fn rewritten_tests(&self) -> Vec<&str> {
        let mut path = "";
        // Only what is above the first hunk is not code. A line of SQL can start with "-- ".
        let mut code = false;
        let mut found = Vec::new();
        for line in self.text.lines() {
            if let Some(name) = file_in(line) {
                path = name;
                code = false;
            } else if line.starts_with("@@ ") {
                code = true;
            } else if code && line.starts_with('-') && is_test(path) && found.last() != Some(&path)
            {
                found.push(path);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_test_that_lost_lines_is_reported() {
        let mut diff = Diff::default();
        add(&mut diff, "src/total.js", Some(b"a\nb\n"), b"a\n");
        add(&mut diff, "test/new.js", None, b"a\n");
        add(&mut diff, "test/more.js", Some(b"a\n"), b"a\nb\n");
        add(&mut diff, "src/total.test.js", Some(b"a\nb\n"), b"a\nc\n");
        add(&mut diff, "src/latest.js", Some(b"a\n"), b"b\n");
        assert_eq!(
            file_in("diff --git a/plan b/x.txt b/plan b/x.txt"),
            Some("plan b/x.txt")
        );
        add(&mut diff, "tests/a.sql", Some(b"-- keep\nx\n"), b"x\n");
        assert_eq!(diff.rewritten_tests(), ["src/total.test.js", "tests/a.sql"]);
    }
}
