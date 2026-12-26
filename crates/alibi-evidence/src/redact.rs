//! Hides what looks like a key or a token before output is kept or shown.

use std::sync::LazyLock;

use regex::{Captures, Regex};

pub(crate) const HIDDEN: &str = "[hidden]";

/// Each pattern hides its group `s`, or the whole match when it has none.
static SECRETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // PEM blocks, cut off or not.
        r"-----BEGIN [A-Z0-9 ]+-----(?:(?s:.*?)-----END [A-Z0-9 ]+-----|[A-Za-z0-9+/=\s\\]*)",
        // Known token shapes.
        r"\b(?:sk-[A-Za-z0-9_\-]{16,}|(?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{16,}|gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,}|(?:AKIA|ASIA)[0-9A-Z]{16}|xox[abeoprs]-[A-Za-z0-9\-]{10,}|AIza[0-9A-Za-z_\-]{30,}|npm_[A-Za-z0-9]{30,}|glpat-[A-Za-z0-9_\-]{20,}|hf_[A-Za-z0-9]{20,}|SG\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,})",
        // JWTs.
        r"\beyJ[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]*",
        // `Bearer x`, and not the word after "bearer" in a sentence.
        r"(?i)\bbearer\s+(?P<s>[A-Za-z0-9._~+/\-]{20,}=*|[A-Za-z._~+/\-]*[0-9][A-Za-z0-9._~+/\-]{7,}=*)",
        r"(?i)\bauthorization:\s*basic\s+(?P<s>[A-Za-z0-9+/=]{8,})",
        // A password inside a URL.
        r"://[^/\s:@]*:(?P<s>[^/\s@]+)@",
        r"://(?P<s>[^/\s:@]{16,})@",
        r"(?i)\bcurl\b[^\n|;]*?\s(?:-u|--user)\s+[^\s:]+:(?P<s>[^\s]+)",
        r"\bmysql\w*\s(?:[^\n|;]*?\s)?-p(?P<s>[^\s]+)",
        r"(?i)\b(?:set-)?cookie:\s*(?P<s>[^\r\n]+)",
        r"\bPASS=(?P<s>[^\s$]\S*)",
        r"(?i)--(?:password|token|secret|api-key)\s+(?P<s>[^\s\-]\S*)",
    ]
    .iter()
    .filter_map(|p| Regex::new(p).ok())
    .collect()
});

/// `NAME=value`, `"name": "value"` and `NAME: value`.
static ASSIGNMENT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(?P<name>[A-Za-z0-9_\-]+)(?P<quote>\\?["']?)(?P<op>[ \t]*[=:][ \t]*)(?P<value>\\"[^"\r\n\\]*\\"|"[^"\r\n]*"|'[^'\r\n]*'|[^\s"',;&]+)"#,
    )
    .ok()
});

fn names_a_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase().replace('-', "_");
    [
        "token",
        "password",
        "passwd",
        "_pwd",
        "_pass",
        "passphrase",
        "secret",
        "apikey",
        "accountkey",
        "key_base",
    ]
        .iter()
        .any(|end| lower.ends_with(end))
        || ["api", "access", "secret", "private", "auth", "client"]
            .iter()
            .any(|kind| lower.ends_with(&format!("{kind}_key")))
        // Other `_KEY` names only in capitals: `sort_key=name` is ordinary.
        || (name.ends_with("_KEY") && !name.bytes().any(|b| b.is_ascii_lowercase()))
}

/// `x-api-key: value` is a header, never prose.
fn lower_header(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("x-")
}

fn hide_assignment(found: &Captures) -> String {
    let (whole, name, value) = (&found[0], &found["name"], &found["value"]);
    let bare = value.trim_matches(['\\', '"', '\'']);
    let colon = found["op"].contains(':');
    // With a colon, prose such as `unexpected token: brace` must stay.
    let written_as_data = !found["quote"].is_empty()
        || lower_header(name)
        || !name.bytes().any(|b| b.is_ascii_lowercase());
    let reference = bare.is_empty()
        || bare.starts_with(['$', '%', '<', '=', '*', '['])
        || matches!(bare, "None" | "null" | "undefined" | "true" | "false");
    if !names_a_secret(name) || reference || (colon && !written_as_data) {
        return whole.to_string();
    }
    format!("{}{HIDDEN}", &whole[..whole.len() - value.len()])
}

pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for pattern in SECRETS.iter() {
        out = pattern
            .replace_all(&out, |found: &Captures| match found.name("s") {
                Some(secret) => {
                    let start = secret.start() - found.get(0).map_or(0, |m| m.start());
                    let end = start + secret.len();
                    format!("{}{HIDDEN}{}", &found[0][..start], &found[0][end..])
                }
                None => HIDDEN.to_string(),
            })
            .into_owned();
    }
    match ASSIGNMENT.as_ref() {
        Some(pattern) => pattern.replace_all(&out, hide_assignment).into_owned(),
        None => out,
    }
}
