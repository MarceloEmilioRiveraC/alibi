//! Small shared pieces: icons, buttons, keys and wording.

use std::sync::atomic::{AtomicBool, Ordering};

use alibi_core::{AgentState, Evidence, EvidenceKind, Level, Millis, Verdict};
use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::motion::Key;
use crate::theme::px;
use crate::theme::*;

/// While something is open over the window, the keyboard does not reach what is under it.
static COVERED: AtomicBool = AtomicBool::new(false);

pub fn cover(on: bool) {
    COVERED.store(on, Ordering::Relaxed);
}

/// Everything that can be pressed says its name to a screen reader and has its place in the
/// order of the Tab key. A test looks for the ones that do not.
pub trait Named: StatefulInteractiveElement + Sized {
    fn named(self, name: impl Into<SharedString>, p: &Palette) -> Self {
        let ring = BoxShadow::new(px(0.), px(0.), p.info).spread_radius(px(2.));
        self.role(Role::Button)
            .aria_label(name)
            .tab_index(0)
            .tab_stop(!COVERED.load(Ordering::Relaxed))
            .focus_visible(move |s| s.shadow(vec![ring.inset()]))
    }
}

impl<T: StatefulInteractiveElement> Named for T {}

/// The last word about a control in a box that scrolls: when the keyboard comes to it, the box
/// brings it into sight.
pub fn in_sight(control: Stateful<Div>) -> impl Element + InteractiveElement {
    control.a11y_disabled(false)
}

/// Words that a screen reader has to find, because they are the answer and not a control.
pub fn spoken(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).role(Role::Group).aria_label(words)
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("alibi/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// Shape and colour both carry the verdict, so it reads without colour.
pub fn verdict_icon(v: Verdict, size: f32, p: &Palette) -> Svg {
    icon(verdict_name(v), size, p.verdict(v))
}

pub fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Proven => "proven",
        Verdict::Outdated => "outdated",
        Verdict::Unproven => "unproven",
        Verdict::Failed => "failed",
    }
}

pub fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Proven => "Proven",
        Verdict::Outdated => "Out of date",
        Verdict::Unproven => "No evidence",
        Verdict::Failed => "Check failed",
    }
}

pub fn state_word(s: AgentState) -> &'static str {
    match s {
        AgentState::Starting => "Starting",
        AgentState::Working => "Working",
        AgentState::NeedsYou => "Needs you",
        AgentState::Done => "Finished",
        AgentState::Failed => "Failed",
        AgentState::Closed => "Closed",
    }
}

/// Who stands behind a piece of evidence.
pub fn checked_by(e: &Evidence) -> &'static str {
    if e.kind == EvidenceKind::Recording && e.subject.is_empty() {
        return "To look at, not proof";
    }
    match (e.kind, e.level) {
        (EvidenceKind::Note, Level::Observed) => "Does not count",
        (EvidenceKind::Note, _) | (_, Level::Claimed) => "Only the agent says so",
        (_, Level::Observed) => "Seen by Alibi",
        (_, Level::Rerun) => "Run again by Alibi",
        (_, Level::Approved) => "Accepted by you",
    }
}

pub fn evidence_icon(kind: EvidenceKind) -> &'static str {
    match kind {
        EvidenceKind::Command => "terminal",
        EvidenceKind::Screenshot => "image",
        EvidenceKind::Recording => "play",
        EvidenceKind::Files => "file",
        EvidenceKind::Server => "server",
        EvidenceKind::Note => "note",
    }
}

pub fn ago(at: Millis, now: Millis) -> String {
    match (now - at).max(0) / 1000 {
        s if s < 10 => "just now".into(),
        s if s < 60 => format!("{s} s ago"),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// The same in the few letters that fit at the end of a row.
pub fn short_ago(at: Millis, now: Millis) -> String {
    match (now - at).max(0) / 1000 {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

pub fn lasted(ms: i64) -> String {
    match ms.max(0) / 1000 {
        0 => "under 1 s".into(),
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// `claude-haiku-5-5` as people say it: Haiku 5.5.
pub fn model_name(id: &str) -> String {
    let rest = match id.strip_prefix("claude-") {
        Some(rest) => rest,
        None if ["haiku", "sonnet", "opus"].contains(&id) => id,
        None => return id.to_string(),
    };
    let mut parts = rest.split('-');
    let family = parts.next().unwrap_or_default();
    let version: Vec<&str> = parts
        .take_while(|p| p.len() < 3 && p.parse::<u32>().is_ok())
        .collect();
    let first = family
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase())
        .into_iter();
    let family: String = first.chain(family.chars().skip(1)).collect();
    if version.is_empty() {
        family
    } else {
        format!("{family} {}", version.join("."))
    }
}

/// Who did the work: the program, its model and where it runs.
pub fn who(a: &alibi_core::Agent) -> String {
    let program = match a.kind.as_str() {
        "claude" => "Claude Code",
        "codex" => "Codex",
        other => other,
    };
    let place = if a.is_local { ", on this computer" } else { "" };
    if a.model.is_empty() {
        format!("{program}{place}")
    } else {
        format!("{program} with {}{place}", model_name(&a.model))
    }
}

/// The start of a long text.
pub fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_string(),
    }
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn key_hint(key: &str, p: &Palette) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .h(px(18.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(p.line)
        .text_size(px(11.))
        .text_color(p.muted)
        .child(key.to_string())
}

pub fn button(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: &str,
    key: &str,
    main: bool,
    p: &Palette,
) -> Key {
    let (fg, bg, over, edge) = if main {
        (
            p.ground,
            p.text,
            p.text.blend(p.ground.opacity(0.08)),
            p.text.blend(p.ground.opacity(0.45)),
        )
    } else {
        (p.text, p.hover, p.select, p.line)
    };
    Key::new(id, edge)
        .named(label.to_string(), p)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(34.))
        .px(px(13.))
        .rounded(px(7.))
        .bg(bg)
        .hover(move |s| s.bg(over))
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(icon(icon_name, 14., fg))
        .child(label.to_string())
        .when(!key.is_empty(), |b| {
            b.child(
                div()
                    .text_size(px(11.))
                    .text_color(fg.opacity(0.62))
                    .child(key.to_string()),
            )
        })
}

/// A button of only a picture, with a name for who cannot see it.
pub fn icon_button(
    id: impl Into<ElementId>,
    picture: &str,
    name: &str,
    p: &Palette,
) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .named(name.to_string(), p)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(picture, 14., p.muted))
}

/// A button that keeps quiet until it is needed: for what is done now and then.
/// How wide the strip is that folds a panel.
pub const RAIL: f32 = 18.;

/// The strip along a panel that folds it and brings it back. It lies on top of a panel that is
/// under the page, and beside one that is on its right.
pub fn fold_rail(
    id: &'static str,
    what: &str,
    shown: bool,
    under: bool,
    p: &Palette,
) -> Stateful<Div> {
    let verb = if shown { "Hide" } else { "Show" };
    let arrow = match (under, shown) {
        (true, true) => "down",
        (true, false) => "up",
        (false, true) => "right",
        (false, false) => "left",
    };
    let (hover, sheet) = (p.hover, p.sheet);
    div()
        .id(id)
        .named(format!("{verb} {what}"), p)
        .aria_expanded(shown)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .when(under, |d| d.w_full().h(px(RAIL)).border_t_1())
        .when(!under, |d| d.h_full().w(px(RAIL)).border_l_1())
        .border_color(p.line)
        .bg(sheet)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(arrow, 12., p.muted))
}

pub fn quiet_button(
    id: &'static str,
    icon_name: &str,
    label: &'static str,
    p: &Palette,
) -> Stateful<Div> {
    let (hover, text) = (p.hover, p.text);
    div()
        .id(id)
        .named(label, p)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(7.))
        .py(px(3.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(p.muted)
        .hover(move |s| s.bg(hover).text_color(text))
        .child(icon(icon_name, 13., p.muted))
        .child(label)
}

pub fn page_title(text: &str) -> Div {
    div()
        .font_family(DISPLAY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(24.))
        .line_height(relative(1.3))
        .child(text.to_string())
}

pub fn small_title(text: &str, p: &Palette) -> Div {
    div()
        .mt(px(20.))
        .mb(px(6.))
        .text_size(px(12.))
        .text_color(p.muted)
        .child(text.to_string())
}

pub fn section(title: &str, total: usize, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(14.))
        .pt(px(16.))
        .pb(px(6.))
        .text_size(px(12.))
        .text_color(p.muted)
        .child(title.to_string())
        .children((total > 0).then(|| total.to_string()))
}

pub fn switch(id: impl Into<ElementId>, name: &str, on: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .named(name.to_string(), p)
        .role(Role::Switch)
        .aria_toggled(on.into())
        .flex()
        .flex_none()
        .items_center()
        .w(px(38.))
        .h(px(22.))
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { p.text } else { p.select })
        .child(crate::motion::throw(
            div()
                .size(px(18.))
                .rounded_full()
                .bg(if on { p.ground } else { p.muted }),
            "knob",
            on,
            px(16.),
        ))
}

/// A file that is chosen or not, and what becomes of it.
pub fn picked_row(
    id: impl Into<ElementId>,
    file: &str,
    word: &str,
    on: bool,
    p: &Palette,
) -> Stateful<Div> {
    let mark = match on {
        true => icon("proven", 14., p.text),
        false => icon("ring", 14., p.muted),
    };
    div()
        .id(id)
        .named(format!("{file}, {word}"), p)
        .role(Role::CheckBox)
        .aria_toggled(on.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(MONO)
                .text_size(px(12.5))
                .when(!on, |d| d.text_color(p.muted))
                .child(file.to_string()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(word.to_string()),
        )
}

#[cfg(test)]
mod tests {
    // The framework has a `test` of its own.
    use core::prelude::v1::test;

    /// The chain of calls that ends at `end`, from the last thing outside it.
    fn chain_before(code: &str, end: usize) -> &str {
        let (mut depth, bytes) = (0, code.as_bytes());
        for at in (0..end).rev() {
            match bytes[at] {
                b')' | b']' | b'}' => depth += 1,
                b'(' | b'[' | b'{' if depth == 0 => return &code[at + 1..end],
                b'(' | b'[' | b'{' => depth -= 1,
                b';' | b',' | b'=' if depth == 0 => return &code[at + 1..end],
                _ => {}
            }
        }
        &code[..end]
    }

    #[test]
    fn everything_that_can_be_pressed_has_a_name() {
        // These give the name themselves.
        let made = [
            "button(",
            "tool(",
            "item(",
            "chip(",
            "switch(",
            "small_row(",
            "colour_choice(",
            "slab(",
            "picked_row(",
        ];
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut nameless = Vec::new();
        let mut seen = 0;
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let code = std::fs::read_to_string(&path).unwrap();
            let code = code.split("#[cfg(test)]").next().unwrap();
            for (at, _) in code.match_indices(".on_click(") {
                seen += 1;
                let has_name = |chain: &str| {
                    chain.contains(".named(") || made.iter().any(|m| chain.contains(m))
                };
                let mut from = at;
                let mut chain = chain_before(code, from);
                // Inside `.when(on, |d| d.on_click(..))` the name is on what is outside.
                while !has_name(chain) && !chain.contains(".id(") && from > chain.len() {
                    from -= chain.len() + 1;
                    chain = chain_before(code, from);
                }
                // The dark around a sheet, which Esc closes too, and the sheet itself.
                let around = chain.contains(".id(\"veil\")") || chain.contains(".id(\"sheet\")");
                if !around && !has_name(chain) {
                    let line = code[..at].lines().count();
                    nameless.push(format!("{}:{line}", path.display()));
                }
            }
        }
        assert!(seen > 90, "{seen}");
        assert!(nameless.is_empty(), "without a name: {nameless:#?}");
    }
}
