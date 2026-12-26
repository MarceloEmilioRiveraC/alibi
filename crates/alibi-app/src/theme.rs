//! Colours, type and spacing. Colour always means a state; everything else is neutral.

use alibi_core::{EventKind, Verdict};
use gpui_kit::component::{Theme as KitTheme, ThemeMode};
use gpui_kit::*;

pub const DISPLAY: &str = "Bahnschrift";
pub const BODY: &str = "Segoe UI Variable Text";
pub const MONO: &str = "Cascadia Mono";

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub name: &'static str,
    pub dark: bool,
    /// Reading surface.
    pub ground: Hsla,
    /// Sidebar and bars.
    pub side: Hsla,
    /// Where proof is shown.
    pub sheet: Hsla,
    pub hover: Hsla,
    pub select: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub good: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub info: Hsla,
    /// The logo, whatever the other colours are.
    pub mark: Hsla,
}

impl Global for Palette {}

struct Hex {
    name: &'static str,
    dark: bool,
    surfaces: [u32; 6],
    text: [u32; 2],
    states: [u32; 4],
}

#[rustfmt::skip]
const THEMES: &[Hex] = &[
    Hex { name: "Graphite", dark: true, surfaces: [0x1a1d1f, 0x141618, 0x101213, 0x23272a, 0x2b3034, 0x2f3438], text: [0xeceae5, 0x9fa5a6], states: [0x63c2a0, 0xf2b34c, 0xf47c64, 0x86aee3] },
    Hex { name: "Paper", dark: false, surfaces: [0xfbfbf9, 0xf0f1ee, 0xffffff, 0xe7e9e5, 0xdde1dc, 0xd6dad5], text: [0x1c2122, 0x5b6464], states: [0x0f7a57, 0x8f5a00, 0xbf3a20, 0x2c62a8] },
    Hex { name: "Tide", dark: true, surfaces: [0x15212b, 0x0f1922, 0x0b141b, 0x1d2c38, 0x243645, 0x29394a], text: [0xe6eef2, 0x9ab0bc], states: [0x5fd0ae, 0xf5bd5b, 0xff8a75, 0x8cbcf5] },
    Hex { name: "High contrast", dark: true, surfaces: [0x000000, 0x000000, 0x000000, 0x1f1f1f, 0x333333, 0x7a7a7a], text: [0xffffff, 0xd6d6d6], states: [0x4ff0b4, 0xffd24a, 0xff9580, 0x9cc8ff] },
];

/// The colours that carry meaning: good, warn, bad and info.
struct Colours {
    name: &'static str,
    dark: [u32; 4],
    light: [u32; 4],
}

#[rustfmt::skip]
const COLOURS: &[Colours] = &[
    Colours { name: "Clear", dark: [0x3fcf6a, 0xff9a2e, 0xff5c5c, 0x4a9eff], light: [0x15803d, 0xb45309, 0xc92a2a, 0x1d63d1] },
    Colours { name: "Vivid", dark: [0x2ee66b, 0xffa01a, 0xff4d5e, 0x2f9bff], light: [0x047a2f, 0xb84a00, 0xd0112b, 0x0057d9] },
    Colours { name: "Soft", dark: [0x6cc788, 0xe8a55c, 0xe87a74, 0x7db0ea], light: [0x2f7a4a, 0x95591a, 0xb04440, 0x3b6ea8] },
    Colours { name: "Grey", dark: [0xb9bdbd, 0xff9a2e, 0xff5c5c, 0xb9bdbd], light: [0x4a5253, 0xb45309, 0xc92a2a, 0x4a5253] },
];

pub fn colour_names() -> impl Iterator<Item = &'static str> {
    COLOURS.iter().map(|c| c.name)
}

pub fn names() -> impl Iterator<Item = &'static str> {
    THEMES.iter().map(|t| t.name)
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

impl Palette {
    pub fn named(name: &str, colours: &str) -> Self {
        let t = THEMES
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .unwrap_or(&THEMES[0]);
        let [ground, side, sheet, hover, select, line] = t.surfaces.map(hex);
        let [text, muted] = t.text.map(hex);
        let set = COLOURS
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(colours))
            .unwrap_or(&COLOURS[0]);
        let own = if t.dark { set.dark } else { set.light };
        let [mut good, mut warn, mut bad, mut info] = own.map(hex);
        let mark = hex(t.states[0]);
        // High contrast is chosen to see better, so nothing may soften it.
        if t.name == "High contrast" {
            [good, warn, bad, info] = t.states.map(hex);
        }
        Self {
            name: t.name,
            dark: t.dark,
            ground,
            side,
            sheet,
            hover,
            select,
            line,
            text,
            muted,
            good,
            warn,
            bad,
            info,
            mark,
        }
    }

    /// The mark of a verdict. Its words are neutral unless something is wrong: see `words`.
    pub fn verdict(&self, v: Verdict) -> Hsla {
        match v {
            Verdict::Proven => self.good,
            Verdict::Outdated | Verdict::Unproven => self.warn,
            Verdict::Failed => self.bad,
        }
    }

    pub fn words(&self, v: Verdict) -> Hsla {
        match v {
            Verdict::Failed => self.bad,
            _ => self.muted,
        }
    }

    /// Changing files is the one step that stands out in a strip.
    pub fn event(&self, k: EventKind) -> Hsla {
        match k {
            EventKind::Read | EventKind::Prompt => self.muted.opacity(0.5),
            EventKind::Run | EventKind::Done => self.muted.opacity(0.75),
            EventKind::Edit => self.info,
            EventKind::Waiting => self.warn,
            EventKind::Error => self.bad,
        }
    }
}

/// Makes `name` the theme of the window and of the library's own controls.
pub fn apply(name: &str, colours: &str, cx: &mut App) {
    let p = Palette::named(name, colours);
    KitTheme::change(
        if p.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let kit = KitTheme::global_mut(cx);
    kit.font_family = BODY.into();
    kit.mono_font_family = MONO.into();
    kit.radius = px(6.);
    let c = &mut kit.colors;
    c.background = p.ground;
    c.foreground = p.text;
    c.muted = p.hover;
    c.muted_foreground = p.muted;
    c.border = p.line;
    c.input = p.line;
    c.popover = p.side;
    c.popover_foreground = p.text;
    c.primary = p.text;
    c.primary_hover = p.text.opacity(0.9);
    c.primary_active = p.text.opacity(0.8);
    c.primary_foreground = p.ground;
    c.accent = p.select;
    c.accent_foreground = p.text;
    c.list_active = p.select;
    c.caret = p.text;
    c.ring = p.info;
    c.scrollbar = p.ground.opacity(0.);
    c.scrollbar_thumb = p.muted.opacity(0.35);
    c.scrollbar_thumb_hover = p.muted.opacity(0.6);
    c.selection = p.info.opacity(0.35);
    cx.set_global(p);
    cx.refresh_windows();
}

pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}
