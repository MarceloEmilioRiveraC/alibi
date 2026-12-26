//! What the user chose, in one small file they can also edit by hand.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// The set of colours that carry meaning.
    pub colours: String,
    pub motion: bool,
    pub terminal_text: f32,
    /// Send an agent back when it changed files and nothing proves they work.
    pub require_proof: bool,
    /// Ask for a short report, with a recording if a page changed.
    pub ask_report: bool,
    /// Flash the taskbar button when an agent needs an answer.
    pub call_me: bool,
    /// Days that finished work is kept.
    pub keep_days: u32,
    /// Workers running at once, with a model on this computer and with an account.
    pub local_workers: u32,
    pub other_workers: u32,
    /// Folders used before, the last one first.
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "Graphite".into(),
            colours: "Clear".into(),
            motion: true,
            terminal_text: 14.,
            require_proof: false,
            ask_report: true,
            call_me: true,
            keep_days: 30,
            local_workers: 1,
            other_workers: 4,
            recent: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join("settings.json"), text);
        }
    }

    pub fn used(&mut self, folder: &Path) {
        self.recent.retain(|f| f != folder);
        self.recent.insert(0, folder.into());
        self.recent.truncate(8);
    }
}
