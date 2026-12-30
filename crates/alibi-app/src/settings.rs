//! What the user chose, in one small file they can also edit by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use alibi_core::Id;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::app::View;
use crate::keys::Keys;
use crate::tree::By;

const FILE: &str = "settings.json";

/// What is behind the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behind {
    #[default]
    Solid,
    Wallpaper,
    Picture,
}

/// What closing the window does while agents work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Closing {
    #[default]
    Ask,
    /// Only the window goes. The agents go on, and the icon beside the clock brings it back.
    Stay,
    Leave,
}

/// Where the window was.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub maximized: bool,
}

/// How the user arranged the list of sessions.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Arranged {
    pub by: By,
    pub pinned: BTreeSet<Id>,
    pub archived: BTreeSet<Id>,
    pub names: BTreeMap<Id, String>,
    /// Groups and sessions the user opened or closed by hand.
    pub open: BTreeMap<String, bool>,
    /// The colour of each project, by its folder.
    pub colours: BTreeMap<String, usize>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// The set of colours that carry meaning.
    pub colours: String,
    pub motion: bool,
    /// How big everything is, 1 being the usual, and how much room rows get.
    pub size: f32,
    pub room: f32,
    /// How wide the list of sessions and the panel about an agent are.
    pub side: f32,
    pub side_shown: bool,
    pub about: f32,
    pub about_shown: bool,
    /// How much of the page of a finished work its proof takes.
    pub proof: f32,
    pub proof_shown: bool,
    pub behind: Behind,
    pub picture: Option<PathBuf>,
    pub arranged: Arranged,
    pub terminal_text: f32,
    /// Send an agent back when it changed files and nothing proves they work.
    pub require_proof: bool,
    /// Ask for a short report, with a recording if a page changed.
    pub ask_report: bool,
    /// Say it, on the taskbar and beside the clock, when an agent asks or finishes.
    pub call_me: bool,
    /// Also when a session finishes, and not only when somebody asks.
    pub call_finished: bool,
    pub sound: bool,
    pub closing: Closing,
    pub place: Option<Place>,
    /// Days that finished work is kept.
    pub keep_days: u32,
    /// Workers running at once, with a model on this computer and with an account.
    pub local_workers: u32,
    pub other_workers: u32,
    /// How a new session starts: the program that leads, a model and an effort, both empty for
    /// what each program uses by itself.
    #[serde(deserialize_with = "read_leader")]
    pub leader: String,
    pub model: String,
    pub effort: String,
    /// New sessions get a copy of the project of their own.
    pub own_copy: bool,
    /// New sessions can be followed and answered from the phone.
    pub phone: bool,
    /// What every agent is told before anything else, in the user's words.
    pub instructions: String,
    /// What no agent may do.
    #[serde(deserialize_with = "alibi_core::read_blocks")]
    pub blocks: Vec<alibi_core::Block>,
    pub scheduled: Vec<crate::schedule::Scheduled>,
    /// The program that opens files. Empty for the first one found.
    pub editor: String,
    /// The page Alibi opens with.
    pub opens: View,
    /// Shortcuts that are not the usual ones.
    pub keys: Keys,
    /// Folders used before, the last one first.
    pub recent: Vec<PathBuf>,
    /// What another version of Alibi knows and this one does not. It stays in the file.
    #[serde(flatten)]
    pub other: Map<String, Value>,
    /// The file is there and could not be opened, so nothing is written over it.
    #[serde(skip)]
    closed: bool,
}

/// It was a place in a list of three before.
fn read_leader<'de, D: serde::Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(id) => id,
        Value::Number(n) if n.as_u64() == Some(2) => crate::overlay::LOCAL.into(),
        _ => String::new(),
    })
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "Graphite".into(),
            colours: "Clear".into(),
            motion: true,
            size: 1.,
            room: 1.,
            side: crate::sidebar::WIDTH,
            side_shown: true,
            about: 380.,
            about_shown: true,
            proof: 0.48,
            proof_shown: true,
            behind: Behind::Solid,
            picture: None,
            arranged: Arranged::default(),
            terminal_text: 14.,
            require_proof: true,
            ask_report: true,
            call_me: true,
            call_finished: true,
            sound: true,
            closing: Closing::Ask,
            place: None,
            keep_days: 30,
            local_workers: 1,
            other_workers: 4,
            leader: String::new(),
            model: String::new(),
            effort: String::new(),
            own_copy: false,
            phone: false,
            instructions: String::new(),
            blocks: Vec::new(),
            scheduled: Vec::new(),
            editor: String::new(),
            opens: View::Work,
            keys: Keys::new(),
            recent: Vec::new(),
            other: Map::new(),
            closed: false,
        }
    }
}

/// Takes one value after another, and tells the names of those that do not fit.
fn gather<T: Default + Serialize + serde::de::DeserializeOwned>(
    read: Map<String, Value>,
) -> (T, Vec<String>) {
    let (mut chosen, mut wrong) = (T::default(), Vec::new());
    for (name, value) in read {
        let mut all = serde_json::to_value(&chosen).unwrap_or_default();
        all[&name] = value;
        match serde_json::from_value(all) {
            Ok(better) => chosen = better,
            Err(_) => wrong.push(name),
        }
    }
    (chosen, wrong)
}

impl Settings {
    /// What the user chose, and what is wrong with the file if somebody left a mistake in it.
    /// One bad value does not take the others with it.
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let file = dir.join(FILE);
        // Another program can have it for a moment.
        let read = || {
            let busy = |r: &std::io::Result<_>| {
                r.as_ref()
                    .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
            };
            let mut read = std::fs::read(&file);
            for _ in 0..5 {
                if !busy(&read) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
                read = std::fs::read(&file);
            }
            read
        };
        let text = match read() {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => {
                let why = format!(
                    "settings.json could not be opened ({e}), so this is the usual setup. What you change now is not kept."
                );
                let usual = Self {
                    closed: true,
                    ..Self::default()
                };
                return (usual, Some(why));
            }
        };
        // The next save writes over it, and with it over every name and pin.
        let kept = dir.join("settings.unread.json");
        let keep = || _ = std::fs::copy(&file, &kept);
        let read = match serde_json::from_str::<Map<String, Value>>(&text) {
            Ok(read) => read,
            Err(e) => {
                keep();
                let why = format!(
                    "settings.json could not be read ({e}), so this is the usual setup. Your file is kept in {}.",
                    kept.display()
                );
                return (Self::default(), Some(why));
            }
        };
        let arranged = read.get("arranged").cloned();
        let blocks = read.get("blocks").and_then(|b| b.as_array().map(Vec::len));
        let (mut chosen, mut wrong) = gather::<Self>(read);
        // One that is wrong is left out, and the user has to know that it stops nothing.
        if blocks.is_some_and(|n| n > chosen.blocks.len()) && !wrong.contains(&"blocks".into()) {
            wrong.push("blocks".into());
        }
        // The names and the pins are the work of the user, so one of them does not cost the others.
        if let Some(Value::Object(arranged)) =
            arranged.filter(|_| wrong.contains(&"arranged".into()))
        {
            let names;
            (chosen.arranged, names) = gather(arranged);
            wrong.retain(|name| name != "arranged");
            wrong.extend(names);
        }
        if !wrong.is_empty() {
            keep();
        }
        let problem = (!wrong.is_empty()).then(|| {
            let names = wrong.join(", ");
            format!(
                "settings.json has a value that could not be used: {names}. Your file is kept in {}.",
                kept.display()
            )
        });
        (chosen, problem)
    }

    pub fn save(&self, dir: &Path) {
        if self.closed {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::create_dir_all(dir);
            // In one move, so closing in the middle never leaves half a file.
            let new = dir.join("settings.new.json");
            if std::fs::write(&new, text).is_ok() {
                let _ = std::fs::rename(&new, dir.join(FILE));
            }
        }
    }

    pub fn used(&mut self, folder: &Path) {
        self.recent.retain(|f| f != folder);
        self.recent.insert(0, folder.into());
        self.recent.truncate(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_that_cannot_be_read_is_told_and_the_others_stay() {
        let dir = std::env::temp_dir().join(format!("alibi-blocks-{}", alibi_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = r#"{"blocks": [{"what": "file", "has": "*.lock", "on": true},
                                   {"what": "network", "has": "x.com", "on": true}]}"#;
        std::fs::write(dir.join(FILE), text).unwrap();
        let (read, problem) = Settings::load(&dir);
        assert_eq!(read.blocks.len(), 1);
        assert_ne!(read.blocks[0].id, 0);
        assert!(problem.unwrap().contains("blocks"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mistake_in_the_file_does_not_cost_the_rest() {
        let dir = std::env::temp_dir().join(format!("alibi-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut mine = Settings {
            size: 1.15,
            ..Default::default()
        };
        mine.arranged.names.insert(7, "Cart".into());
        mine.save(&dir);
        let (read, problem) = Settings::load(&dir);
        assert_eq!((read.size, problem), (1.15, None));

        let good = std::fs::read_to_string(dir.join(FILE)).unwrap();
        let odd = good.replace("\"size\": 1.15", "\"size\": \"big\"");
        assert_ne!(good, odd);
        std::fs::write(dir.join(FILE), odd).unwrap();
        let (read, problem) = Settings::load(&dir);
        assert_eq!((read.size, read.arranged.names[&7].as_str()), (1., "Cart"));
        assert!(problem.unwrap().contains("size"));

        // Another version knows more ways to group, and something this one never heard of.
        let newer =
            good.replace("\"by\": \"", "\"by\": \"moon_")
                .replacen('{', "{\"moon\": [1],", 1);
        std::fs::write(dir.join(FILE), &newer).unwrap();
        let (read, problem) = Settings::load(&dir);
        assert_eq!(
            (read.size, read.arranged.names[&7].as_str()),
            (1.15, "Cart")
        );
        assert!(problem.unwrap().contains(": by."));
        let kept = std::fs::read_to_string(dir.join("settings.unread.json")).unwrap();
        assert_eq!(kept, newer);
        read.save(&dir);
        let saved = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(saved.contains("\"moon\""), "{saved}");

        std::fs::write(dir.join(FILE), &good[..good.len() - 9]).unwrap();
        assert!(Settings::load(&dir).1.is_some());
        let kept = std::fs::read_to_string(dir.join("settings.unread.json")).unwrap();
        assert_eq!(kept, good[..good.len() - 9]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
