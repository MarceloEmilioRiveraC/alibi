//! The patches of `apply_patch`, which changes many files at once, as one change for each file.

use std::path::PathBuf;

use serde_json::{Value, json};

/// The tool and the arguments of each change, in the common language. It takes a header that is
/// written a little differently, as the programs do: one that is missed is a file nobody checked.
pub fn changes(patch: &str) -> Vec<(&'static str, Value)> {
    let mut all: Vec<(&'static str, String, String, String)> = Vec::new();
    for line in patch.lines() {
        let begins = [
            ("*** Add File:", "Write"),
            ("*** Update File:", "Edit"),
            ("*** Delete File:", "Edit"),
            ("*** Move to:", "Edit"),
        ];
        // The mark that some editors leave at the beginning of a file is nothing for OpenCode.
        let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
        let bare = line.trim_matches(blank);
        let begun = begins
            .iter()
            .find_map(|(start, tool)| Some((*tool, bare.strip_prefix(start)?)));
        if let Some((tool, path)) = begun {
            all.push((
                tool,
                path.trim_matches(blank).into(),
                String::new(),
                String::new(),
            ));
            continue;
        }
        let Some((_, _, old, new)) = all.last_mut() else {
            continue;
        };
        let (goes, comes) = match line.chars().next() {
            Some('-') => (true, false),
            Some('+') => (false, true),
            Some(' ') => (true, true),
            _ => continue,
        };
        for (text, _) in [(old, goes), (new, comes)]
            .into_iter()
            .filter(|(_, is)| *is)
        {
            text.push_str(&line[1..]);
            text.push('\n');
        }
    }
    let input = |(tool, path, old, new): (&'static str, String, String, String)| match tool {
        "Write" => (tool, json!({ "file_path": path, "content": new })),
        _ => (
            tool,
            json!({ "file_path": path, "old_string": old, "new_string": new }),
        ),
    };
    all.into_iter().map(input).collect()
}

/// The changes of a patch that travels inside a command, for the blocks about files.
pub fn hidden(said: &Value) -> Vec<Value> {
    let command = said["tool_input"]["command"].as_str().unwrap_or_default();
    if said["tool_name"] != "Bash" || !command.contains("*** Begin Patch") {
        return Vec::new();
    }
    let mut said = said.clone();
    if let Some((goes, _)) = command.trim_start().split_once("&&")
        && let Some(to) = goes.strip_prefix("cd ")
    {
        let to = to.trim().trim_matches(['"', '\'']);
        let folder = PathBuf::from(said["cwd"].as_str().unwrap_or_default());
        said["cwd"] = json!(folder.join(to).display().to_string());
    }
    let all = split(said, command).into_iter();
    all.filter(|one| one["tool_name"] != "Bash").collect()
}

/// One hook for each file of a patch, with a call of its own.
pub fn split(said: Value, patch: &str) -> Vec<Value> {
    let all = changes(patch);
    if all.is_empty() {
        return vec![said];
    }
    let call = said["tool_use_id"].as_str().unwrap_or_default().to_string();
    let folder = PathBuf::from(said["cwd"].as_str().unwrap_or_default());
    let one = |(n, (tool, mut input)): (usize, (&str, Value))| {
        let mut one = said.clone();
        // One that is whole already stays as it is.
        let path = folder.join(input["file_path"].as_str().unwrap_or_default());
        input["file_path"] = json!(path.display().to_string());
        one["tool_name"] = json!(tool);
        one["tool_input"] = input;
        one["tool_use_id"] = json!(format!("{call}#{n}"));
        one
    };
    all.into_iter().enumerate().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_that_is_written_differently_is_still_one() {
        let patch = "*** Begin Patch\n  *** Update File: .env\n-a\n+b\n*** Add File:c.txt\n+x\n\
                     \t*** Delete File: d";
        let files = changes(patch).into_iter();
        let files: Vec<_> = files.map(|(_, input)| input["file_path"].clone()).collect();
        assert_eq!(files, [".env", "c.txt", "d"]);
        let marked = changes("\u{feff}*** Update File: \u{feff}a\n-1\n+2");
        assert_eq!(marked[0].1["file_path"], "a");
        let added = changes("*** Add File: a\n+*** Add File: b\n");
        assert_eq!(added.len(), 1);
    }

    #[test]
    fn a_patch_is_a_change_for_each_file() {
        let patch = "*** Begin Patch\n*** Add File: a.txt\n+one\n*** Update File: b/c.rs\n@@ fn x\n \
                     same\n-old\n+new\n*** Delete File: d.txt\n*** End Patch";
        let all = split(
            json!({ "tool_name": "apply_patch", "tool_use_id": "7", "cwd": "C:\\p" }),
            patch,
        );
        assert_eq!(all.len(), 3);
        assert_eq!(
            all[0]["tool_input"],
            json!({ "file_path": "C:\\p\\a.txt", "content": "one\n" })
        );
        assert_eq!(all[1]["tool_input"]["old_string"], "same\nold\n");
        assert_eq!(all[1]["tool_input"]["new_string"], "same\nnew\n");
        assert_eq!(
            (&all[2]["tool_name"], &all[2]["tool_use_id"]),
            (&json!("Edit"), &json!("7#2"))
        );
    }
}
