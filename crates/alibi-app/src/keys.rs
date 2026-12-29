//! The shortcuts. Everyone starts with the usual ones, and can change most of them.

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;

use gpui_kit::*;

use crate::app::*;

/// Where a shortcut works: everywhere, or not while something is being written.
const ANYWHERE: &str = "Alibi";
const BROWSING: &str = "Browse";

pub struct Shortcut {
    pub name: &'static str,
    pub label: &'static str,
    usual: &'static str,
    place: &'static str,
    does: fn() -> Box<dyn Action>,
}

macro_rules! shortcuts {
    ($($name:literal $label:literal $usual:literal $place:ident $action:ident),+ $(,)?) => {
        pub const SHORTCUTS: &[Shortcut] = &[$(Shortcut {
            name: $name,
            label: $label,
            usual: $usual,
            place: $place,
            does: || Box::new($action),
        }),+];
    };
}

shortcuts!(
    "next_waiting" "Go to who needs you" "n" BROWSING NextWaiting,
    "accept" "Accept the work" "a" BROWSING Accept,
    "send_back" "Send it back" "s" BROWSING SendBack,
    "check_again" "Run its checks again" "r" BROWSING CheckAgain,
    "comment" "Comment on a line of the change" "c" BROWSING Comment,
    "read" "Mark a file of the change as read" "v" BROWSING FileRead,
    "next_task" "Next work to review" "j" BROWSING NextTask,
    "previous_task" "Previous work" "k" BROWSING PreviousTask,
    "undo" "Undo" "ctrl-z" BROWSING TakeBack,
    "find" "Find or run" "ctrl-k" BROWSING Find,
    "new" "New session" "ctrl-n" BROWSING NewSession,
    "side" "Show or hide the sidebar" "ctrl-b" BROWSING ToggleSide,
    "work" "Go to Work" "ctrl-1" ANYWHERE ShowWork,
    "review" "Go to Review" "ctrl-2" ANYWHERE ShowReview,
    "agents" "Go to Agents" "ctrl-3" ANYWHERE ShowAgents,
    "timeline" "Go to Timeline" "ctrl-4" ANYWHERE ShowTimeline,
    "back" "Back" "alt-left" BROWSING GoBack,
    "forward" "Forward" "alt-right" BROWSING GoForward,
    "look" "Next look" "ctrl-shift-t" ANYWHERE NextTheme,
    "settings" "Settings" "ctrl-," ANYWHERE OpenSettings,
    "keys" "These shortcuts" "f1" ANYWHERE ShowKeys,
);

/// The ones that stay. In a terminal the plain ones belong to its program, so those take Shift.
fn fixed() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("down", NextClaim, Some(BROWSING)),
        KeyBinding::new("left", Before, Some(BROWSING)),
        KeyBinding::new("right", After, Some(BROWSING)),
        KeyBinding::new("up", PreviousClaim, Some(BROWSING)),
        KeyBinding::new("?", ShowKeys, Some(BROWSING)),
        KeyBinding::new("ctrl-shift-k", Find, Some(ANYWHERE)),
        KeyBinding::new("ctrl-shift-n", NewSession, Some(ANYWHERE)),
        KeyBinding::new("ctrl-shift-b", ToggleSide, Some(ANYWHERE)),
        KeyBinding::new("escape", Cancel, Some(BROWSING)),
        KeyBinding::new("escape", Cancel, Some("Open")),
        KeyBinding::new("down", FoundNext, Some("Finding > Input")),
        KeyBinding::new("up", FoundPrevious, Some("Finding > Input")),
        KeyBinding::new("tab", NextControl, Some(BROWSING)),
        KeyBinding::new("shift-tab", PreviousControl, Some(BROWSING)),
        KeyBinding::new("tab", NextControl, Some("Open")),
        KeyBinding::new("shift-tab", PreviousControl, Some("Open")),
        KeyBinding::new("down", NextControl, Some("Menu")),
        KeyBinding::new("up", PreviousControl, Some("Menu")),
        KeyBinding::new("tab", NextControl, Some("Menu")),
        KeyBinding::new("shift-tab", PreviousControl, Some("Menu")),
        KeyBinding::new("escape", Leave, Some("Menu")),
        KeyBinding::new("escape", Leave, Some("Filtering")),
        KeyBinding::new("escape", Cancel, Some("Commenting")),
        // The component library moves with these in the whole window. In a terminal, and in a page,
        // they belong to what runs there: Shift Tab changes the permission mode of Claude Code.
        KeyBinding::new("tab", NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
        KeyBinding::new("ctrl-c", NoAction, Some("Terminal")),
        // The way out of there without a mouse.
        KeyBinding::new("f6", NextControl, Some("Terminal")),
        KeyBinding::new("shift-f6", PreviousControl, Some("Terminal")),
        KeyBinding::new("tab", NextControl, Some("Commenting")),
        KeyBinding::new("shift-tab", PreviousControl, Some("Commenting")),
    ]
}

/// What the user changed: the keys by the name of the shortcut.
pub type Keys = BTreeMap<String, String>;

thread_local! {
    /// The ones of the component library, which are there before ours.
    static THEIRS: OnceCell<Vec<KeyBinding>> = const { OnceCell::new() };
    /// What each shortcut takes now, as it is written beside a button.
    static WRITTEN: RefCell<BTreeMap<&'static str, String>> = const { RefCell::new(BTreeMap::new()) };
}

fn read(keys: &str) -> Option<Keystroke> {
    Keystroke::parse_with_os(keys, OperatingSystem::Windows).ok()
}

/// The keys of a shortcut, as written in the settings.
fn keys_of<'a>(shortcut: &Shortcut, mine: &'a Keys) -> &'a str {
    match mine.get(shortcut.name).filter(|keys| read(keys).is_some()) {
        Some(keys) => keys,
        None => shortcut.usual,
    }
}

pub fn bind(mine: &Keys, cx: &mut App) {
    let known = cx.key_bindings();
    let theirs = THEIRS.with(|all| {
        let all = all.get_or_init(|| known.borrow().bindings().cloned().collect());
        all.clone()
    });
    let place = |context: &str| {
        KeyBindingContextPredicate::parse(context)
            .ok()
            .map(Into::into)
    };
    let own: Vec<KeyBinding> = SHORTCUTS
        .iter()
        .filter_map(|s| {
            let keys = keys_of(s, mine);
            KeyBinding::load(keys, (s.does)(), place(s.place), false, None, cx).ok()
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(theirs.into_iter().chain(fixed()).chain(own));
    WRITTEN.with(|written| {
        *written.borrow_mut() = (SHORTCUTS.iter())
            .map(|s| (s.name, written_out(keys_of(s, mine))))
            .collect();
    });
}

/// The keys of a shortcut for the user to read.
pub fn hint(name: &str) -> String {
    let known = WRITTEN.with(|written| written.borrow().get(name).cloned());
    known.unwrap_or_else(|| {
        let shortcut = SHORTCUTS.iter().find(|s| s.name == name);
        shortcut.map_or(String::new(), |s| written_out(s.usual))
    })
}

/// `ctrl-shift-k` as it says on the keyboard: Ctrl Shift K.
fn written_out(keys: &str) -> String {
    let Some(stroke) = read(keys) else {
        return keys.to_string();
    };
    let m = stroke.modifiers;
    let held = [
        (m.control, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.platform, "Win"),
    ];
    let mut words: Vec<String> = held
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, word)| word.to_string())
        .collect();
    let mut key = stroke.key;
    if let Some(first) = key.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    words.push(key);
    words.join(" ")
}

/// What the user pressed to be the new keys of `name`, or why they cannot be.
pub fn choose(name: &str, stroke: &Keystroke, mine: &Keys) -> Result<String, String> {
    let shortcut = (SHORTCUTS.iter())
        .find(|s| s.name == name)
        .ok_or("That shortcut does not exist")?;
    let keys = stroke.unparse(OperatingSystem::Windows);
    let held = stroke.modifiers;
    if held.platform {
        return Err("Windows keeps the keys that go with its own".into());
    }
    let moves = [
        "tab",
        "enter",
        "escape",
        "space",
        "up",
        "down",
        "left",
        "right",
        "backspace",
        "delete",
        "home",
        "end",
        "pageup",
        "pagedown",
    ];
    let plain = !held.control && !held.alt;
    if plain && moves.contains(&stroke.key.as_str()) {
        return Err(format!("{} moves around the window", written_out(&keys)));
    }
    let names_a_key = stroke.key.len() > 1;
    if shortcut.place == ANYWHERE && !names_a_key {
        if plain {
            return Err("This one also works while you write, so hold Ctrl or Alt".into());
        }
        let letter = stroke.key.chars().all(|c| c.is_ascii_alphabetic());
        if letter && !(held.control && (held.shift || held.alt)) {
            return Err("In a terminal that belongs to its program. Hold Shift too".into());
        }
    }
    let same = |other: &str| {
        read(other)
            .as_ref()
            .map(|k| (k.modifiers, &k.key) == (held, &stroke.key))
            == Some(true)
    };
    if let Some(other) = SHORTCUTS
        .iter()
        .find(|s| s.name != name && same(keys_of(s, mine)))
    {
        return Err(format!(
            "{} is already: {}",
            written_out(&keys),
            other.label
        ));
    }
    if ["ctrl-c", "ctrl-v", "ctrl-x", "ctrl-a"]
        .into_iter()
        .any(same)
    {
        return Err(format!(
            "{} is to copy, paste or select",
            written_out(&keys)
        ));
    }
    if [
        "ctrl-shift-k",
        "ctrl-shift-n",
        "ctrl-shift-b",
        "f6",
        "shift-f6",
        "?",
    ]
    .into_iter()
    .any(same)
    {
        return Err(format!("{} already does something", written_out(&keys)));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn try_out(name: &str, keys: &str, mine: &Keys) -> Result<String, String> {
        choose(name, &read(keys).unwrap(), mine)
    }

    #[test]
    fn no_two_shortcuts_take_the_same_keys() {
        for s in SHORTCUTS {
            assert_eq!(try_out(s.name, s.usual, &Keys::new()), Ok(s.usual.into()));
        }
    }

    #[test]
    fn keys_that_belong_to_something_else_are_refused() {
        let mut mine = Keys::new();
        assert_eq!(try_out("accept", "y", &mine), Ok("y".into()));
        assert!(
            try_out("accept", "j", &mine)
                .unwrap_err()
                .contains("Next work")
        );
        // A terminal would never get its Ctrl+C.
        assert!(try_out("work", "ctrl-c", &mine).is_err());
        assert!(try_out("accept", "ctrl-c", &mine).is_err());
        assert!(try_out("work", "backspace", &mine).is_err());
        assert!(try_out("accept", "ctrl-g", &mine).is_ok());
        assert!(try_out("work", "w", &mine).is_err());
        assert!(try_out("work", "ctrl-shift-w", &mine).is_ok());
        assert!(try_out("accept", "tab", &mine).is_err());
        assert!(try_out("accept", "ctrl-shift-k", &mine).is_err());
        // Once it moves away, its old keys are free.
        mine.insert("next_task".into(), "y".into());
        assert_eq!(try_out("accept", "j", &mine), Ok("j".into()));
        assert!(try_out("accept", "y", &mine).is_err());
    }

    /// What takes these keys, with the component library's own ones there too.
    fn takes(keys: &str, places: &[&str]) -> Vec<String> {
        let theirs = [
            KeyBinding::new("tab", NextControl, Some("Root")),
            KeyBinding::new("shift-tab", PreviousControl, Some("Root")),
            KeyBinding::new("ctrl-c", TakeBack, Some("Root")),
        ];
        let all = Keymap::new(theirs.into_iter().chain(fixed()).collect());
        let places: Vec<_> = places
            .iter()
            .map(|p| KeyContext::parse(p).unwrap())
            .collect();
        let (found, _) = all.bindings_for_input(&[read(keys).unwrap()], &places);
        let own = SHORTCUTS
            .iter()
            .filter(|s| s.place == ANYWHERE && s.usual == keys);
        let own = own.map(|s| s.name.to_string());
        let found = found.iter().map(|b| b.action().name().to_string());
        found.chain(own).collect()
    }

    #[test]
    fn the_keys_of_claude_code_reach_its_terminal() {
        let terminal = ["Root", "Alibi", "Terminal"];
        for keys in [
            // Shift Tab changes the permission mode, and Tab takes what it suggests.
            "shift-tab",
            "tab",
            "escape",
            "enter",
            "up",
            "down",
            "left",
            "right",
            "alt-left",
            "alt-right",
            "ctrl-left",
            "ctrl-right",
            "alt-m",
            "alt-p",
            "alt-t",
            "alt-o",
            "alt-b",
            "alt-f",
            "alt-d",
            "alt-y",
            "alt-v",
            "alt-enter",
            "shift-enter",
            "ctrl-enter",
            "ctrl-a",
            "ctrl-b",
            "ctrl-c",
            "ctrl-d",
            "ctrl-e",
            "ctrl-f",
            "ctrl-g",
            "ctrl-j",
            "ctrl-k",
            "ctrl-l",
            "ctrl-n",
            "ctrl-o",
            "ctrl-p",
            "ctrl-r",
            "ctrl-s",
            "ctrl-t",
            "ctrl-u",
            "ctrl-v",
            "ctrl-w",
            "ctrl-x",
            "ctrl-y",
            "ctrl-z",
            "ctrl-_",
            "ctrl-]",
            "ctrl-h",
            "alt-w",
            "shift-up",
            "shift-down",
            "ctrl-up",
            "ctrl-down",
            "ctrl-home",
            "ctrl-end",
            "alt-up",
            "alt-down",
            "space",
            "?",
            "home",
            "end",
            "pageup",
            "pagedown",
        ] {
            assert_eq!(takes(keys, &terminal), Vec::<String>::new(), "{keys}");
        }
        // Everywhere else they move around the window, and there is a way out of the terminal.
        assert!(!takes("shift-tab", &["Root", "Alibi Browse"]).is_empty());
        assert!(!takes("f6", &terminal).is_empty());
        assert!(!takes("ctrl-1", &terminal).is_empty());
    }

    #[test]
    fn keys_are_written_as_on_the_keyboard() {
        assert_eq!(written_out("ctrl-shift-k"), "Ctrl Shift K");
        assert_eq!(written_out("ctrl-,"), "Ctrl ,");
        assert_eq!(written_out("f1"), "F1");
    }
}
