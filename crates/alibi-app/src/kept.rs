//! What the user wrote and nobody read yet. It waits in a file of its own, so that closing Alibi
//! does not cost a comment, a note or the task of a new session.

use std::path::Path;

use alibi_core::Id;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::app::Alibi;
use crate::overlay::{Draft, Overlay};
use crate::remarks::Remark;

const FILE: &str = "unsent.json";

#[derive(Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Words {
    pub drafts: Vec<(Draft, String)>,
    pub remarks: Vec<(Id, Vec<Remark>)>,
    /// The name and the task of the sessions that did not start.
    pub new: Vec<(String, String)>,
}

impl Words {
    pub fn load(dir: &Path) -> Self {
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save(&self, dir: &Path) {
        if *self == Self::default() {
            let _ = std::fs::remove_file(dir.join(FILE));
        } else if let Ok(text) = serde_json::to_string(self) {
            let new = dir.join("unsent.new.json");
            if std::fs::write(&new, text).is_ok() {
                let _ = std::fs::rename(&new, dir.join(FILE));
            }
        }
    }
}

impl Alibi {
    /// Writes down what waits to be sent.
    pub fn keep_words(&mut self, cx: &App) {
        // Before the history is read, nobody knows which work still exists.
        if self.is_demo() || !self.loaded {
            return;
        }
        let (tasks, agents) = (&self.world.tasks, &self.world.agents);
        self.drafts.retain(|draft, _| match draft {
            Draft::Note(id, _) | Draft::Remark(id, _) | Draft::Commit(id) | Draft::Made(id) => {
                tasks.contains_key(id)
            }
            Draft::Letter(id) => agents.contains_key(id),
        });
        self.remarks
            .retain(|id, all| !all.is_empty() && tasks.contains_key(id));
        let sheets = self.kept_new.iter().chain(self.starting.values());
        let sheets = sheets.filter_map(|sheet| match sheet {
            Overlay::New { name, task, .. } => {
                let (name, task) = (name.read(cx).value(), task.read(cx).value());
                Some((name.to_string(), task.to_string()))
            }
            _ => None,
        });
        let new = self.kept_words.iter().cloned().chain(sheets).collect();
        let words = Words {
            drafts: self.drafts.clone().into_iter().collect(),
            remarks: self.remarks.clone().into_iter().collect(),
            new,
        };
        if words != self.words {
            words.save(&self.data);
            self.words = words;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remarks::Spot;
    use core::prelude::v1::test;

    #[test]
    fn what_was_not_sent_is_there_the_next_time() {
        let dir = std::env::temp_dir().join(format!("alibi-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Words::load(&dir), Words::default());
        let at = Spot {
            file: "a.ts".into(),
            number: Some(3),
            code: "let a = 1".into(),
            nth: 0,
        };
        let words = Words {
            drafts: vec![
                (Draft::Note(4, true), "Go on".into()),
                (Draft::Remark(4, at.clone()), "Why".into()),
            ],
            remarks: vec![(
                4,
                vec![Remark {
                    at,
                    text: "Rename it".into(),
                }],
            )],
            new: vec![("Cart".into(), "Fix it".into())],
        };
        words.save(&dir);
        assert_eq!(Words::load(&dir), words);
        Words::default().save(&dir);
        assert!(!dir.join(FILE).exists(), "nothing waits, so nothing stays");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
