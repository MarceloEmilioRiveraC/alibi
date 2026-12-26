//! Small shared pieces: icons, buttons, keys and wording.

use std::sync::atomic::{AtomicBool, Ordering};

use alibi_core::{AgentState, Evidence, EvidenceKind, Level, Millis, Verdict};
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
    let Some(rest) = id.strip_prefix("claude-") else {
        return id.to_string();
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
