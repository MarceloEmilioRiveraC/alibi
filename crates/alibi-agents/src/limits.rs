//! How much of a ChatGPT account is used. Codex knows it and tells with its own sign in, which
//! Alibi never sees. Claude Code tells the same by itself, in its status line.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

use alibi_core::Millis;
use serde_json::{Value, json};

use crate::process::Job;

/// How long Codex gets. It asks its servers.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// How long it lasts before it starts again.
    pub minutes: u64,
    pub used: f32,
    pub resets: Option<Millis>,
}

/// It takes a second or more, so never on the thread of the window. `None` when nobody can tell:
/// no Codex, no account, no network.
pub fn chatgpt() -> Option<Vec<Limit>> {
    let program = crate::find("codex")?;
    let mut child = crate::worker::quiet(program)
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // It would go on listening, so it ends with this.
    let job = Job::new().and_then(|job| job.take(child.as_raw_handle(), child.id()).map(|()| job));
    if job.is_err() {
        let _ = child.kill();
        return None;
    }
    let (mut input, output) = (child.stdin.take()?, child.stdout.take()?);
    let who = json!({ "clientInfo": { "name": "alibi", "version": env!("CARGO_PKG_VERSION") } });
    for said in [
        json!({ "id": 1, "method": "initialize", "params": who }),
        json!({ "method": "initialized" }),
        json!({ "id": 2, "method": "account/rateLimits/read" }),
    ] {
        writeln!(input, "{said}").ok()?;
    }
    let (out, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let lines = BufReader::new(output).lines().map_while(Result::ok);
        let mut said = lines.filter_map(|l| serde_json::from_str::<Value>(&l).ok());
        let _ = out.send(said.find(|said| said["id"] == 2));
    });
    let said = answer.recv_timeout(PATIENCE).ok().flatten();
    drop(job);
    let _ = child.wait();
    read(&said?["result"])
}

fn read(said: &Value) -> Option<Vec<Limit>> {
    let all = said.get("rateLimits").filter(|l| l.is_object())?;
    let windows = [&all["primary"], &all["secondary"]].into_iter();
    let mut limits: Vec<Limit> = windows
        .filter_map(|w| {
            Some(Limit {
                minutes: w["windowDurationMins"].as_u64()?,
                used: w["usedPercent"].as_f64()?.clamp(0., 100.) as f32,
                resets: w["resetsAt"].as_i64().map(|at| at.saturating_mul(1000)),
            })
        })
        .collect();
    limits.sort_by_key(|l| l.minutes);
    (!limits.is_empty()).then_some(limits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_codex_says_is_read_in_order() {
        let window = |used: i64, minutes: i64| json!({ "usedPercent": used, "windowDurationMins": minutes, "resetsAt": 1_800_000_000 });
        let said = json!({ "rateLimits": { "primary": window(14, 10_080), "secondary": window(140, 300) } });
        let limits = read(&said).unwrap();
        assert_eq!((limits[0].minutes, limits[0].used), (300, 100.));
        assert_eq!((limits[1].minutes, limits[1].used), (10_080, 14.));
        assert_eq!(limits[1].resets, Some(1_800_000_000_000));
        let one = json!({ "rateLimits": { "primary": window(14, 10_080), "secondary": null } });
        assert_eq!(read(&one).unwrap().len(), 1);
        assert_eq!(read(&json!({ "rateLimits": { "primary": null } })), None);
        assert_eq!(read(&Value::Null), None);
    }
}
