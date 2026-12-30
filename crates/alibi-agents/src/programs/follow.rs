//! Reads what a program writes down of its session while it works.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use alibi_core::Usage;
use serde_json::{Value, json};

/// How much of the end of a long session is read, to know how it stands.
const END: u64 = 256 * 1024;

/// A file with one JSON in each line, that only grows.
#[derive(Default)]
pub(crate) struct File {
    at: u64,
    /// The beginning of a line that is not all there yet.
    rest: Vec<u8>,
    pub begun: bool,
}

impl File {
    /// What it got since the last time.
    pub fn more(&mut self, path: &Path) -> Option<Vec<Value>> {
        let mut file = std::fs::File::open(path).ok()?;
        let length = file.metadata().ok()?.len();
        if self.at == 0 {
            self.at = length.saturating_sub(END);
        }
        if length <= self.at {
            return None;
        }
        file.seek(SeekFrom::Start(self.at)).ok()?;
        self.at += file.read_to_end(&mut self.rest).ok()? as u64;
        let end = self.rest.iter().rposition(|b| *b == b'\n')?;
        let next = self.rest.split_off(end + 1);
        let whole = std::mem::replace(&mut self.rest, next);
        let lines = whole.split(|b| *b == b'\n');
        Some(
            lines
                .filter_map(|l| serde_json::from_slice(l).ok())
                .collect(),
        )
    }
}

pub(crate) fn tells(usage: Usage) -> Value {
    json!({ "hook_event_name": "AlibiUsage", "usage": usage })
}

/// The part of its context that is taken.
pub(crate) fn percent(used: &Value, room: &Value) -> Option<f32> {
    let (used, room) = (used.as_f64()?, room.as_f64().filter(|r| *r > 0.)?);
    Some((used / room * 100.).clamp(0., 100.) as f32)
}
