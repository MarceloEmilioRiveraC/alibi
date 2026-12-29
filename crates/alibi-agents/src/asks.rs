//! What an agent waits for: a permission, the answer to a question or a yes to its plan. The
//! agent stays held until the user answers in Alibi, or prefers the terminal.

use alibi_core::{Id, Millis, now};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub question: String,
    /// The label and what it means.
    pub options: Vec<(String, String)>,
    /// More than one can be chosen.
    pub many: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wants {
    /// To use a tool. All of what it would do, never cut short: it is what the user says yes to.
    Tool {
        tool: String,
        what: String,
    },
    Answers(Vec<Choice>),
    Plan(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// Which held hook the answer goes to.
    pub held: u64,
    pub agent_id: Id,
    /// In a few words, for a list.
    pub short: String,
    pub wants: Wants,
    /// When it began to wait.
    pub since: Millis,
    tool: String,
    input: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Allow,
    /// The labels chosen for each question, in order.
    Answers(Vec<Vec<String>>),
    Deny,
    /// The terminal asks, as if Alibi was not there.
    Terminal,
}

impl Wants {
    pub fn read(tool: &str, input: &Value) -> Self {
        let words = |value: &Value| value.as_str().map(visible);
        if tool == "AskUserQuestion" {
            let read = |q: &Value| {
                let option = |o: &Value| {
                    let means = words(&o["description"]).unwrap_or_default();
                    Some((words(&o["label"])?, means))
                };
                let options = q["options"].as_array()?.iter().map(option);
                Some(Choice {
                    question: words(&q["question"])?,
                    options: options.collect::<Option<_>>()?,
                    many: q["multiSelect"] == true,
                })
            };
            let all = input["questions"].as_array();
            let all = all.and_then(|all| all.iter().map(read).collect::<Option<Vec<_>>>());
            // Something new in the shape of a question is shown whole, and answered there.
            if let Some(all) = all.filter(|a| !a.is_empty()) {
                return Wants::Answers(all);
            }
        }
        if tool == "ExitPlanMode"
            && let Some(plan) = words(&input["plan"])
        {
            return Wants::Plan(plan);
        }
        let mut lines = Vec::new();
        for (name, value) in input.as_object().into_iter().flatten() {
            let value = words(value).unwrap_or_else(|| visible(&value.to_string()));
            match name.as_str() {
                "command" => lines.insert(0, value),
                _ if value.contains('\n') => lines.push(format!("{}:\n{value}", visible(name))),
                _ => lines.push(format!("{}: {value}", visible(name))),
            }
        }
        Wants::Tool {
            tool: visible(tool),
            what: lines.join("\n"),
        }
    }
}

impl Request {
    pub fn new(held: u64, agent_id: Id, short: String, tool: &str, input: Value) -> Self {
        Self {
            held,
            agent_id,
            short,
            wants: Wants::read(tool, &input),
            since: now(),
            tool: tool.into(),
            input,
        }
    }

    /// Whether this call that came back is the one that waited.
    pub(crate) fn is(&self, tool: &str, input: &Value) -> bool {
        let same = |key: &str| !input[key].is_null() && input[key] == self.input[key];
        self.tool == tool && (*input == self.input || same("questions") || same("file_path"))
    }

    /// What Claude Code is told. `None` when the reply does not fit what was asked.
    pub fn said(&self, reply: &Reply) -> Option<Value> {
        let decision = match (reply, &self.wants) {
            (Reply::Terminal, _) => return Some(json!({})),
            (Reply::Allow, Wants::Tool { .. }) if self.tool != "AskUserQuestion" => {
                match self.tool.as_str() {
                    "ExitPlanMode" => json!({ "behavior": "allow", "updatedInput": self.input }),
                    _ => json!({ "behavior": "allow" }),
                }
            }
            (Reply::Allow, Wants::Plan(_)) => {
                json!({ "behavior": "allow", "updatedInput": self.input })
            }
            (Reply::Answers(chosen), Wants::Answers(asked)) => {
                if chosen.len() != asked.len() || chosen.iter().any(Vec::is_empty) {
                    return None;
                }
                let mut input = self.input.clone();
                let mut answers = serde_json::Map::new();
                // Their own words, which `visible` may have changed.
                for (q, chosen) in input["questions"].as_array()?.iter().zip(chosen) {
                    let known = q["options"].as_array()?;
                    let own = |label: &String| {
                        let mut labels = known.iter().filter_map(|o| o["label"].as_str());
                        labels.find(|l| visible(l) == *label)
                    };
                    let labels: Option<Vec<&str>> = chosen.iter().map(own).collect();
                    answers.insert(q["question"].as_str()?.into(), json!(labels?.join(", ")));
                }
                input["answers"] = answers.into();
                json!({ "behavior": "allow", "updatedInput": input })
            }
            (Reply::Deny, wants) => {
                let why = match wants {
                    Wants::Plan(_) => {
                        "The user did not approve this plan. Ask what to change before going on."
                    }
                    Wants::Answers(_) => {
                        "The user does not want to answer this. Go on with what you know, and say \
                         what you assumed."
                    }
                    Wants::Tool { .. } => {
                        "The user did not allow this. Do not do the same in another way: go on \
                         without it, or ask what to do instead."
                    }
                };
                json!({ "behavior": "deny", "message": why })
            }
            _ => return None,
        };
        Some(json!({ "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        } }))
    }
}

/// Characters that hide or turn around what is written, made visible. A command could look like
/// another one because of them.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = ' ';
    for c in text.replace("\r\n", "\n").chars() {
        // The one that gives an emoji its colours hides nothing.
        let colours = c == '\u{fe0f}' && last >= '\u{2190}';
        last = c;
        let hides = matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
            // Letters without a picture, and what changes the one before.
            | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{2800}' | '\u{3164}' | '\u{ffa0}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'
            // Spaces that are not the space.
            | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
            && !colours;
        if hides || c.is_control() && !matches!(c, '\n' | '\t') {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(tool: &str, input: Value) -> Request {
        Request::new(1, 1, String::new(), tool, input)
    }

    fn decision(r: &Request, reply: Reply) -> Value {
        r.said(&reply).unwrap()["hookSpecificOutput"]["decision"].clone()
    }

    #[test]
    fn all_of_a_command_is_shown_and_nothing_hides_in_it() {
        let long = format!("echo {}; rm -rf / \u{202e}cba", "x".repeat(900));
        let r = request(
            "Bash",
            json!({ "command": long, "description": "Harmless" }),
        );
        let Wants::Tool { what, .. } = &r.wants else {
            panic!("{:?}", r.wants)
        };
        assert!(what.starts_with("echo x") && what.contains("rm -rf / <U+202E>cba"));
        assert!(what.ends_with("description: Harmless"), "{what}");
        assert_eq!(decision(&r, Reply::Allow), json!({ "behavior": "allow" }));
        assert_eq!(decision(&r, Reply::Deny)["behavior"], "deny");
        assert_eq!(r.said(&Reply::Terminal), Some(json!({})));
        // An answer to a question is not a yes to a command.
        assert_eq!(r.said(&Reply::Answers(vec![vec!["Yes".into()]])), None);
    }

    #[test]
    fn what_looks_like_nothing_is_shown() {
        for c in
            "\u{3164}\u{115f}\u{ffa0}\u{2800}\u{34f}\u{fe0f}\u{e0101}\u{180b}\u{a0}\u{2003}".chars()
        {
            assert!(visible(&format!("rm{c} x")).starts_with("rm<U+"), "{c:?}");
        }
        assert_eq!(
            visible("\u{26a0}\u{fe0f} ma\u{f1}ana"),
            "\u{26a0}\u{fe0f} ma\u{f1}ana"
        );
    }

    #[test]
    fn answers_go_back_with_the_questions_they_belong_to() {
        let option = |l: &str| json!({ "label": l, "description": "why" });
        let input = json!({ "questions": [
            { "question": "Which colour?", "header": "Colour", "multiSelect": false,
              "options": [option("Red"), option("Blue\u{200b}")] },
            { "question": "Where?", "header": "Where", "multiSelect": true,
              "options": [option("Here"), option("There")] },
        ] });
        let r = request("AskUserQuestion", input.clone());
        let some = |all: &[&[&str]]| {
            let all = all
                .iter()
                .map(|a| a.iter().map(|s| s.to_string()).collect());
            Reply::Answers(all.collect())
        };
        let said = decision(&r, some(&[&["Blue<U+200B>"], &["Here", "There"]]));
        assert_eq!(said["updatedInput"]["questions"], input["questions"]);
        assert_eq!(
            said["updatedInput"]["answers"],
            json!({ "Which colour?": "Blue\u{200b}", "Where?": "Here, There" })
        );
        // One left out, or one that nobody offered.
        assert_eq!(r.said(&some(&[&["Red"], &[]])), None);
        assert_eq!(r.said(&some(&[&["Red"]])), None);
        assert_eq!(r.said(&some(&[&["Green"], &["Here"]])), None);
        assert_eq!(r.said(&Reply::Allow), None);
    }

    #[test]
    fn a_question_of_an_unknown_shape_is_not_answered_by_a_yes() {
        let r = request("AskUserQuestion", json!({ "questions": [{ "ask": 1 }] }));
        assert!(matches!(r.wants, Wants::Tool { .. }));
        assert_eq!(r.said(&Reply::Allow), None);
        assert_eq!(r.said(&Reply::Terminal), Some(json!({})));
    }

    #[test]
    fn a_plan_is_approved_as_it_was_written() {
        let input = json!({ "plan": "1. Do it", "planFilePath": "C:/p.md" });
        let r = request("ExitPlanMode", input.clone());
        assert_eq!(r.wants, Wants::Plan("1. Do it".into()));
        assert_eq!(decision(&r, Reply::Allow)["updatedInput"], input);
    }
}
