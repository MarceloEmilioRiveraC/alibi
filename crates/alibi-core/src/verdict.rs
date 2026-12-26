//! Fixed rules decide the verdict. No model judges another model's work.

use crate::{Evidence, EvidenceKind, Level, Verdict};

/// The verdict of a task: its weakest claim decides.
pub fn verdict<'a, C>(claims: C, tree_hash: &str) -> Verdict
where
    C: IntoIterator<Item = &'a [Evidence]>,
{
    claims
        .into_iter()
        .filter(|evidence| !is_look(evidence))
        .map(|evidence| claim_verdict(evidence, tree_hash))
        .min_by_key(|v| rank(*v))
        .unwrap_or(Verdict::Unproven)
}

/// Whether it only lets the user look: Alibi opened the page by itself, and nobody said what it
/// should show. Such a recording has no subject.
pub fn is_look(evidence: &[Evidence]) -> bool {
    let look = |e: &Evidence| e.kind == EvidenceKind::Recording && e.subject.is_empty();
    !evidence.is_empty() && evidence.iter().all(look)
}

/// `evidence` in any order; for each subject only the newest check counts.
pub fn claim_verdict(evidence: &[Evidence], tree_hash: &str) -> Verdict {
    let counts = |e: &&Evidence| {
        let look = e.kind == EvidenceKind::Recording && e.subject.is_empty();
        e.kind != EvidenceKind::Note && e.level != Level::Claimed && !look
    };
    let age = |e: &Evidence| (e.created_at, e.id);

    // The user's own approval settles the claim until something newer happens.
    let newest = evidence.iter().filter(counts).max_by_key(|e| age(e));
    if let Some(e) = newest.filter(|e| e.level == Level::Approved) {
        return if e.tree_hash == tree_hash {
            Verdict::Proven
        } else {
            Verdict::Outdated
        };
    }

    evidence
        .iter()
        .filter(counts)
        .filter(|e| e.level != Level::Approved)
        .filter(|e| {
            !evidence
                .iter()
                .filter(counts)
                .any(|other| age(other) > age(e) && covers(&other.subject, &e.subject))
        })
        .map(|e| match (e.passed, e.tree_hash == tree_hash) {
            (false, _) => Verdict::Failed,
            (true, false) => Verdict::Outdated,
            (true, true) => Verdict::Proven,
        })
        .min_by_key(|v| rank(*v))
        .unwrap_or(Verdict::Unproven)
}

/// Everything the project's test runner has, as people start it.
const ALL_TESTS: &[&str] = &[
    "bun test",
    "cargo test",
    "go test ./...",
    "jest",
    "npm run test",
    "npm test",
    "npx jest",
    "npx vitest",
    "npx vitest run",
    "pnpm test",
    "pytest",
    "python -m pytest",
    "uv run pytest",
    "vitest run",
    "yarn test",
];

/// They change what is printed, not what is checked.
const QUIET: &[&str] = &[
    "-q",
    "-v",
    "-vv",
    "-s",
    "-x",
    "--nocapture",
    "--",
    "--silent",
    "--no-header",
];

/// `cargo test` also ran what `cargo test cart` had checked. Anything else that differs may
/// check less, so only the same command replaces its older result.
fn covers(newer: &str, older: &str) -> bool {
    let plain = |s: &str| -> String {
        let words = s
            .split(' ')
            .filter(|w| !QUIET.contains(w) && !w.starts_with("--tb="));
        words.collect::<Vec<_>>().join(" ")
    };
    let (newer, older) = (plain(newer), plain(older));
    if newer == older {
        return true;
    }
    let runner = newer.rsplit(" && ").next().unwrap_or_default();
    ALL_TESTS.contains(&runner)
        && older
            .strip_prefix(newer.as_str())
            .and_then(|rest| rest.strip_prefix(' '))
            .is_some_and(|names| names.split(' ').all(|w| !w.starts_with('-') || w == "-k"))
}

fn rank(v: Verdict) -> u8 {
    match v {
        Verdict::Failed => 0,
        Verdict::Outdated => 1,
        Verdict::Unproven => 2,
        Verdict::Proven => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Level::*;
    use Verdict::*;

    fn check(at: i64, subject: &str, level: Level, passed: bool, tree: &str) -> Evidence {
        Evidence {
            id: at,
            claim_id: 1,
            kind: EvidenceKind::Command,
            level,
            passed,
            tree_hash: tree.into(),
            summary: String::new(),
            subject: subject.into(),
            blob: None,
            created_at: at,
        }
    }

    #[test]
    fn a_claim_is_judged_by_its_newest_current_checks() {
        let cases: Vec<(&str, Vec<Evidence>, Verdict)> = vec![
            ("nothing", vec![], Unproven),
            (
                "only the agent says so",
                vec![check(1, "cargo test", Claimed, true, "now")],
                Unproven,
            ),
            (
                "seen by Alibi",
                vec![check(1, "cargo test", Observed, true, "now")],
                Proven,
            ),
            (
                "files changed later",
                vec![check(1, "cargo test", Rerun, true, "old")],
                Outdated,
            ),
            (
                "failed",
                vec![check(1, "cargo test", Observed, false, "now")],
                Failed,
            ),
            (
                "one test failed, then all of them passed",
                vec![
                    check(1, "cargo test cart", Observed, false, "old"),
                    check(2, "cargo test", Observed, true, "now"),
                ],
                Proven,
            ),
            (
                "all failed, then only one test passed",
                vec![
                    check(1, "cargo test", Observed, false, "old"),
                    check(2, "cargo test cart", Observed, true, "now"),
                ],
                Failed,
            ),
            (
                "a named file that the bare runner may skip",
                vec![
                    check(1, "node --test scripts/check.mjs", Observed, false, "old"),
                    check(2, "node --test", Observed, true, "now"),
                ],
                Failed,
            ),
            (
                "the same tests with other output options",
                vec![
                    check(1, "pytest tests/a.py --tb=short", Observed, false, "old"),
                    check(2, "pytest -q", Observed, true, "now"),
                ],
                Proven,
            ),
            (
                "a weaker check passed after the strict one failed",
                vec![
                    check(1, "cargo clippy -- -D warnings", Observed, false, "old"),
                    check(2, "cargo clippy", Observed, true, "now"),
                ],
                Failed,
            ),
            (
                "one package passed after two failed",
                vec![
                    check(1, "cargo test -p core -p store", Observed, false, "old"),
                    check(2, "cargo test -p core", Observed, true, "now"),
                ],
                Failed,
            ),
            (
                "failed, fixed, passed",
                vec![
                    check(1, "cargo test", Observed, false, "old"),
                    check(2, "cargo test", Observed, true, "now"),
                ],
                Proven,
            ),
            (
                "one of two checks fails",
                vec![
                    check(1, "cargo test", Observed, true, "now"),
                    check(2, "lint", Observed, false, "now"),
                ],
                Failed,
            ),
            (
                "an old pass does not hide a new failure",
                vec![
                    check(2, "cargo test", Observed, false, "now"),
                    check(1, "cargo test", Observed, true, "now"),
                ],
                Failed,
            ),
            (
                "you approved it",
                vec![
                    check(1, "cargo test", Observed, false, "now"),
                    check(2, "you", Approved, true, "now"),
                ],
                Proven,
            ),
            (
                "approved, then changed",
                vec![check(1, "you", Approved, true, "old")],
                Outdated,
            ),
            (
                "approved, then a check failed",
                vec![
                    check(1, "you", Approved, true, "now"),
                    check(2, "cargo test", Observed, false, "now"),
                ],
                Failed,
            ),
        ];
        for (name, evidence, expected) in cases {
            assert_eq!(claim_verdict(&evidence, "now"), expected, "{name}");
        }
    }

    #[test]
    fn an_agents_words_are_never_proof() {
        let mut note = check(1, "note", Observed, true, "now");
        note.kind = EvidenceKind::Note;
        assert_eq!(claim_verdict(&[note], "now"), Unproven);
    }

    #[test]
    fn the_weakest_claim_decides_the_task() {
        let ok = [check(1, "a", Observed, true, "now")];
        let old = [check(1, "b", Observed, true, "old")];
        let bad = [check(1, "c", Observed, false, "now")];
        assert_eq!(verdict([], "now"), Unproven);
        assert_eq!(verdict([&ok[..]], "now"), Proven);
        assert_eq!(verdict([&ok[..], &[]], "now"), Unproven);
        assert_eq!(verdict([&ok[..], &old, &[]], "now"), Outdated);
        assert_eq!(verdict([&ok[..], &old, &bad], "now"), Failed);
    }
}
