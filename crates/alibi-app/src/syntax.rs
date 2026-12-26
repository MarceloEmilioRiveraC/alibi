//! The colours of code, line by line. It knows words, texts, numbers and comments, which is what
//! helps to read a change, and nothing of what they mean.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Word,
    Text,
    Number,
    Comment,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Language {
    /// What starts a comment that goes to the end of the line.
    comment: Option<&'static str>,
    /// Whether `/* */` is one too.
    block: bool,
    words: &'static [&'static str],
    /// In Rust a single quote starts a lifetime more often than a letter.
    rust: bool,
}

const C_WORDS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "bool",
    "boolean",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "crate",
    "default",
    "defer",
    "delete",
    "do",
    "double",
    "dyn",
    "else",
    "enum",
    "export",
    "extends",
    "extern",
    "false",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "goto",
    "if",
    "impl",
    "implements",
    "import",
    "in",
    "instanceof",
    "int",
    "interface",
    "let",
    "long",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "namespace",
    "new",
    "nil",
    "null",
    "of",
    "override",
    "package",
    "private",
    "protected",
    "pub",
    "public",
    "range",
    "readonly",
    "ref",
    "return",
    "self",
    "static",
    "struct",
    "super",
    "switch",
    "this",
    "throw",
    "throws",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "union",
    "unsafe",
    "use",
    "using",
    "val",
    "var",
    "virtual",
    "void",
    "where",
    "while",
    "yield",
];
const HASH_WORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "begin", "break", "case",
    "class", "continue", "def", "del", "do", "done", "elif", "else", "elsif", "end", "ensure",
    "esac", "except", "export", "false", "fi", "finally", "for", "from", "function", "global",
    "if", "import", "in", "is", "lambda", "local", "module", "nil", "nonlocal", "not", "null",
    "or", "param", "pass", "raise", "require", "rescue", "return", "self", "then", "true", "try",
    "unless", "until", "while", "with", "yield",
];
const SQL_WORDS: &[&str] = &[
    "ADD",
    "ALTER",
    "AND",
    "AS",
    "ASC",
    "BEGIN",
    "BY",
    "CASE",
    "COMMIT",
    "CREATE",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DROP",
    "ELSE",
    "END",
    "EXISTS",
    "FOREIGN",
    "FROM",
    "GROUP",
    "HAVING",
    "IF",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "LEFT",
    "LIKE",
    "LIMIT",
    "NOT",
    "NULL",
    "ON",
    "OR",
    "ORDER",
    "PRIMARY",
    "REFERENCES",
    "ROLLBACK",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "VALUES",
    "VIEW",
    "WHEN",
    "WHERE",
    "WITH",
];

/// The language of a file, by its name. `None` for what is not code, or not known.
pub fn language(path: &str) -> Option<Language> {
    let (_, end) = path.rsplit_once('.')?;
    let end = end.to_ascii_lowercase();
    let of = |comment, block, words| Language {
        comment,
        block,
        words,
        rust: end == "rs",
    };
    Some(match &*end {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "rs" | "go" | "java"
        | "kt" | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "dart" | "php" | "scala"
        | "zig" | "vue" | "svelte" | "scss" | "less" => of(Some("//"), true, C_WORDS),
        "css" => of(None, true, &[]),
        "json" | "jsonc" => of(Some("//"), false, &["false", "null", "true"]),
        "html" | "xml" | "svg" => of(None, false, &[]),
        "py" | "rb" | "sh" | "bash" | "yml" | "yaml" | "toml" | "ps1" | "ex" | "exs" => {
            of(Some("#"), false, HASH_WORDS)
        }
        "sql" => of(Some("--"), true, SQL_WORDS),
        "lua" => of(Some("--"), false, HASH_WORDS),
        _ => return None,
    })
}

/// The end of the text that starts at `from` with a quote, if it ends in this line.
fn text_end(line: &str, from: usize, rust: bool) -> Option<usize> {
    let quote = line[from..].chars().next()?;
    let mut escaped = false;
    for (i, c) in line[from + 1..].char_indices() {
        if rust && quote == '\'' && i > 3 {
            return None;
        }
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return Some(from + 1 + i + 1),
            _ => {}
        }
    }
    None
}

/// What each part of a line is, in order. `inside` says whether a comment of the line before goes
/// on here, and is left as the next line needs it.
pub fn inks(line: &str, language: Language, inside: &mut bool) -> Vec<(Range<usize>, Ink)> {
    let mut out: Vec<(Range<usize>, Ink)> = Vec::new();
    // A file that a program wrote in one line is not read by anybody.
    if line.len() > 5_000 {
        return out;
    }
    let mut at = 0;
    while at < line.len() {
        let rest = &line[at..];
        if *inside || (language.block && rest.starts_with("/*")) {
            let skip = if *inside { 0 } else { 2 };
            let end = rest[skip..].find("*/").map(|i| at + skip + i + 2);
            *inside = end.is_none();
            let end = end.unwrap_or(line.len());
            out.push((at..end, Ink::Comment));
            at = end;
            continue;
        }
        // A colour or an address can have the sign of a comment in it.
        let free = !line[..at].ends_with([':', '&']) || language.comment == Some("--");
        if free && language.comment.is_some_and(|c| rest.starts_with(c)) {
            out.push((at..line.len(), Ink::Comment));
            break;
        }
        let c = rest.chars().next().unwrap_or(' ');
        let part = |c: char| c.is_alphanumeric() || c == '_';
        if matches!(c, '"' | '\'' | '`') {
            let end = text_end(line, at, language.rust);
            if let Some(end) = end {
                out.push((at..end, Ink::Text));
            }
            at = end.unwrap_or(at + 1);
        } else if part(c) {
            let end = rest.find(|c| !part(c)).map_or(line.len(), |i| at + i);
            let word = &line[at..end];
            let upper = || word.to_ascii_uppercase();
            if c.is_ascii_digit() {
                out.push((at..end, Ink::Number));
            } else if language.words.binary_search(&word).is_ok()
                || language.comment == Some("--")
                    && language.words.binary_search(&&*upper()).is_ok()
            {
                // A field or a key can be called like that.
                if !line[..at].ends_with('.') || line[..at].ends_with("..") {
                    out.push((at..end, Ink::Word));
                }
            }
            at = end;
        } else {
            at += c.len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn read(path: &str, lines: &[&str]) -> String {
        let language = language(path).unwrap();
        let mut inside = false;
        let mut out = Vec::new();
        for line in lines {
            for (at, ink) in inks(line, language, &mut inside) {
                out.push(format!("{ink:?} {}", &line[at]));
            }
        }
        out.join("; ")
    }

    #[test]
    fn code_is_told_apart() {
        for words in [C_WORDS, HASH_WORDS, SQL_WORDS] {
            assert!(words.is_sorted(), "they are looked up by halves");
        }
        assert_eq!(
            read("a.ts", &["const url = 'http://x'; // año 2"]),
            "Word const; Text 'http://x'; Comment // año 2"
        );
        assert_eq!(
            read(
                "a.rs",
                &[
                    "fn f<'a>(x: &'a str) -> char { 'x' }",
                    "/* one",
                    "two */ 7u8"
                ]
            ),
            "Word fn; Word char; Text 'x'; Comment /* one; Comment two */; Number 7u8"
        );
        assert_eq!(read("a.py", &["if it's: # no"]), "Word if; Comment # no");
        assert_eq!(
            read("a.sql", &["select 1 -- x"]),
            "Word select; Number 1; Comment -- x"
        );
        assert_eq!(read("a.js", &["map.delete(\"ñ\\\"\")"]), "Text \"ñ\\\"\"");
        assert!(language("notes.md").is_none());
    }
}
