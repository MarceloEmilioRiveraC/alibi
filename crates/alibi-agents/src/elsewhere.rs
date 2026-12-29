//! The sessions of Claude Code that are open on this computer and that Alibi did not start, as
//! Claude Code itself lists them. Alibi only looks: their hooks do not report here.

use alibi_core::Millis;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Doing {
    Works,
    /// What it waits for, in the words of Claude Code.
    Waits(String),
    Idle,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    /// Its id for Claude Code, the same that `Agent::external_id` has.
    pub session: String,
    pub name: String,
    pub folder: String,
    pub doing: Doing,
    pub since: Millis,
}

/// Runs the program, so never on the thread of the window. `None` when it cannot tell.
pub fn list() -> Option<Vec<Elsewhere>> {
    let said = crate::worker::quiet(crate::launch::program())
        .args(["agents", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    read(&serde_json::from_slice(&said.stdout).ok()?)
}

fn read(said: &Value) -> Option<Vec<Elsewhere>> {
    let text = |a: &Value, key: &str| a[key].as_str().map(crate::visible).unwrap_or_default();
    let one = |a: &Value| {
        let why = || match text(a, "waitingFor") {
            why if why.is_empty() => "your answer".into(),
            why => why,
        };
        let doing = match (a["status"].as_str(), a["state"].as_str()) {
            (Some("waiting"), _) | (_, Some("blocked")) => Doing::Waits(why()),
            (Some("busy"), _) | (None, Some("working")) => Doing::Works,
            (_, Some("failed")) => Doing::Failed,
            // It ended, so it is not open anywhere.
            (None, _) => return None,
            _ => Doing::Idle,
        };
        Some(Elsewhere {
            session: text(a, "sessionId"),
            name: text(a, "name"),
            folder: text(a, "cwd"),
            doing,
            since: a["startedAt"].as_i64().unwrap_or_default(),
        })
    };
    Some(said.as_array()?.iter().filter_map(one).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_session_says_what_it_does() {
        // The shape that Claude Code 2.1.358 gives, and the states its documentation names.
        let one = |more: Value| {
            let mut a = json!({ "cwd": "C:\\dev", "kind": "interactive", "startedAt": 5,
                                "sessionId": "s", "name": "n" });
            for (k, v) in more.as_object().unwrap() {
                a[k] = v.clone();
            }
            read(&json!([a])).unwrap().pop().map(|e| e.doing)
        };
        assert_eq!(
            one(json!({ "pid": 1, "status": "busy" })),
            Some(Doing::Works)
        );
        assert_eq!(
            one(json!({ "pid": 1, "status": "idle" })),
            Some(Doing::Idle)
        );
        let waits = json!({ "pid": 1, "status": "waiting", "waitingFor": "permission prompt" });
        assert_eq!(one(waits), Some(Doing::Waits("permission prompt".into())));
        let blocked = Doing::Waits("your answer".into());
        assert_eq!(one(json!({ "state": "blocked" })), Some(blocked));
        assert_eq!(one(json!({ "state": "done" })), None);
        assert_eq!(one(json!({ "state": "failed" })), Some(Doing::Failed));
        assert_eq!(read(&json!({ "error": "no" })), None);
    }
}
