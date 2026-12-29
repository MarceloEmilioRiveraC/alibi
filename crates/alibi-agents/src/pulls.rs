//! The pull request of a session: Claude Code finds it, and the program of GitHub, if it is
//! there, knows how its checks go. Alibi only reads.

use std::path::Path;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Approved,
    Pending,
    ChangesAsked,
    Draft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    pub url: String,
    pub review: Option<Review>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checks {
    pub passed: usize,
    pub running: usize,
    /// The names of those that failed.
    pub failed: Vec<String>,
}

/// What an `AlibiUsage` says of it. `None` while there is no open one.
pub(crate) fn read(said: &Value) -> Option<Pull> {
    let pr = &said["pr"];
    let url = pr["url"].as_str()?;
    // It is opened with a click, so nothing but a page.
    let page =
        url.starts_with("https://") && !url.contains(|c: char| c.is_whitespace() || c.is_control());
    page.then_some(())?;
    Some(Pull {
        number: pr["number"].as_u64()?,
        url: url.into(),
        review: match pr["review_state"].as_str() {
            Some("approved") => Some(Review::Approved),
            Some("pending") => Some(Review::Pending),
            Some("changes_requested") => Some(Review::ChangesAsked),
            Some("draft") => Some(Review::Draft),
            _ => None,
        },
    })
}

/// Asks GitHub how the checks go. It takes a while, so never on the thread of the window.
/// `None` when nobody can tell: another place, no program, no account.
pub fn checks(pull: &Pull, folder: &Path) -> Option<Checks> {
    pull.url.starts_with("https://github.com/").then_some(())?;
    let gh = crate::find("gh")?;
    let said = crate::process::quiet(gh)
        .args(["pr", "checks", &pull.url, "--json", "bucket,name"])
        .current_dir(folder)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    // It also ends with an error when a check failed or runs, and says everything all the same.
    count(&String::from_utf8_lossy(&said.stdout))
}

fn count(said: &str) -> Option<Checks> {
    let all: Vec<Value> = serde_json::from_str(said).ok()?;
    let mut checks = Checks::default();
    for check in all {
        match check["bucket"].as_str() {
            Some("pass") => checks.passed += 1,
            Some("pending") => checks.running += 1,
            Some("fail" | "cancel") => {
                let name = check["name"].as_str().unwrap_or("A check");
                checks.failed.push(crate::visible(name));
            }
            _ => {}
        }
    }
    Some(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pull_request_is_read_and_only_a_page_can_be_opened() {
        let said = |url: &str| json!({ "pr": { "number": 12, "url": url, "review_state": "changes_requested" } });
        let pull = read(&said("https://github.com/a/b/pull/12")).unwrap();
        assert_eq!((pull.number, pull.review), (12, Some(Review::ChangesAsked)));
        assert_eq!(read(&said("file:///C:/Windows/System32/calc.exe")), None);
        assert_eq!(read(&said("https://a.b/ --x")), None);
        assert_eq!(read(&json!({})), None);
        let unknown =
            json!({ "pr": { "number": 1, "url": "https://a.b/1", "review_state": "new" } });
        assert_eq!(read(&unknown).unwrap().review, None);
    }

    #[test]
    fn checks_are_counted_by_how_they_ended() {
        let said = r#"[{"bucket":"pass","name":"a"},{"bucket":"fail","name":"lint"},
            {"bucket":"cancel","name":"e2e"},{"bucket":"pending","name":"b"},{"bucket":"skipping","name":"c"}]"#;
        let checks = count(said).unwrap();
        assert_eq!((checks.passed, checks.running), (1, 1));
        assert_eq!(checks.failed, ["lint", "e2e"]);
        // GitHub says it in words when there are none.
        assert_eq!(count("no checks reported"), None);
    }
}
