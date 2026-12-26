//! Turns a key press into the bytes a terminal program expects.
//! Plain text does not come through here: the window sends it as typed text,
//! so accents, dead keys and AltGr keep working on any keyboard layout.

use alacritty_terminal::term::TermMode;

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Mods {
    fn code(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
    }
}

/// Returns `None` when the key is ordinary text.
pub fn encode(key: &str, mods: Mods, mode: TermMode) -> Option<Vec<u8>> {
    let kitty = mode.contains(TermMode::DISAMBIGUATE_ESC_CODES);
    let m = mods.code();
    let csi_u = |code: u32| format!("\x1b[{code};{m}u").into_bytes();

    let special = match key {
        "enter" => Some((13, "\r")),
        "tab" => Some((9, "\t")),
        "backspace" => Some((127, "\x7f")),
        "escape" => Some((27, "\x1b")),
        _ => None,
    };
    if let Some((code, plain)) = special {
        if key == "escape" && kitty && m == 1 {
            return Some(b"\x1b[27u".to_vec());
        }
        if m == 1 {
            return Some(plain.as_bytes().to_vec());
        }
        if kitty {
            return Some(csi_u(code));
        }
        return Some(match key {
            "tab" if mods.shift => b"\x1b[Z".to_vec(),
            // The sequence Claude Code documents for terminals without the extended protocol.
            "enter" => b"\x1b\r".to_vec(),
            "backspace" if mods.ctrl => b"\x08".to_vec(),
            _ if mods.alt => format!("\x1b{plain}").into_bytes(),
            _ => plain.as_bytes().to_vec(),
        });
    }

    let letter = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(letter) = letter {
        return Some(if m > 1 {
            format!("\x1b[1;{m}{letter}").into_bytes()
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        });
    }

    let number = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        _ => None,
    };
    if let Some(number) = number {
        return Some(if m > 1 {
            format!("\x1b[{number};{m}~").into_bytes()
        } else {
            format!("\x1b[{number}~").into_bytes()
        });
    }

    // Ctrl+Alt is AltGr on many layouts, so it is text, not a command.
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if mods.ctrl && !mods.alt {
        if kitty {
            return Some(csi_u(ch as u32));
        }
        if ch.is_ascii_alphabetic() || "[\\]^_".contains(ch) {
            return Some(vec![ch.to_ascii_uppercase() as u8 & 0x1f]);
        }
    }
    if mods.alt && !mods.ctrl {
        return Some(if kitty {
            csi_u(ch as u32)
        } else {
            format!("\x1b{ch}").into_bytes()
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_in_the_plain_and_the_extended_protocol() {
        let none = Mods::default();
        let shift = Mods {
            shift: true,
            ..none
        };
        let ctrl = Mods { ctrl: true, ..none };
        let alt = Mods { alt: true, ..none };
        let altgr = Mods {
            ctrl: true,
            alt: true,
            ..none
        };
        // key, modifiers, plain bytes, extended bytes
        let cases: &[(&str, Mods, Option<&str>, Option<&str>)] = &[
            ("enter", none, Some("\r"), Some("\r")),
            ("enter", shift, Some("\x1b\r"), Some("\x1b[13;2u")),
            ("tab", none, Some("\t"), Some("\t")),
            ("tab", shift, Some("\x1b[Z"), Some("\x1b[9;2u")),
            ("escape", none, Some("\x1b"), Some("\x1b[27u")),
            ("c", ctrl, Some("\x03"), Some("\x1b[99;5u")),
            ("up", none, Some("\x1b[A"), Some("\x1b[A")),
            ("left", ctrl, Some("\x1b[1;5D"), Some("\x1b[1;5D")),
            ("backspace", none, Some("\x7f"), Some("\x7f")),
            ("backspace", ctrl, Some("\x08"), Some("\x1b[127;5u")),
            ("b", alt, Some("\x1bb"), Some("\x1b[98;3u")),
            ("q", altgr, None, None),
            ("@", altgr, None, None),
            ("a", none, None, None),
        ];
        for (key, mods, plain, extended) in cases {
            let expected = |s: &Option<&str>| s.map(|s| s.as_bytes().to_vec());
            assert_eq!(
                encode(key, *mods, TermMode::NONE),
                expected(plain),
                "plain {key}"
            );
            let kitty = TermMode::DISAMBIGUATE_ESC_CODES;
            assert_eq!(
                encode(key, *mods, kitty),
                expected(extended),
                "extended {key}"
            );
        }
        for (key, letter) in [("up", 'A'), ("down", 'B'), ("right", 'C'), ("left", 'D')] {
            let bytes = encode(key, none, TermMode::APP_CURSOR);
            assert_eq!(bytes, Some(format!("\x1bO{letter}").into_bytes()));
        }
    }
}
