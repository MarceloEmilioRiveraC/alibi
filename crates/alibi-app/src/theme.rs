//! Colours, type and spacing. Colour always means a state; everything else is neutral.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use alibi_core::{EventKind, Verdict};
use gpui_kit::component::{Theme as KitTheme, ThemeMode};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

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

/// How big everything is, in thousandths, and how much room rows get.
static SIZE: AtomicU32 = AtomicU32::new(1000);
static ROOM: AtomicU32 = AtomicU32::new(1000);

pub fn resize(size: f32, room: f32) {
    SIZE.store((size.clamp(0.8, 1.6) * 1000.) as u32, Ordering::Relaxed);
    ROOM.store((room.clamp(0.5, 2.) * 1000.) as u32, Ordering::Relaxed);
}

/// A length at the size the user chose. The whole window grows together, so nothing is cut off.
pub fn px(length: f32) -> Pixels {
    gpui_kit::px(length * SIZE.load(Ordering::Relaxed) as f32 / 1000.)
}

/// The space above and below a row, with the room the user chose.
pub fn roomy(length: f32) -> Pixels {
    px(length * ROOM.load(Ordering::Relaxed) as f32 / 1000.)
}

/// Colours that tell projects apart. They never mean a state, and dark words read on all.
#[rustfmt::skip]
pub const BADGES: [u32; 6] = [0xff8a70, 0xff8fc7, 0xb79bff, 0x7fd3e6, 0xf2d06b, 0xcfd3d4];
pub const ON_BADGE: u32 = 0x1c1614;

pub fn badge(colour: usize) -> Hsla {
    hex(BADGES[colour % BADGES.len()])
}

/// How the window looks, as one small file that can be shared or edited by hand.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub name: String,
    pub dark: bool,
    pub ground: String,
    pub side: String,
    pub sheet: String,
    pub hover: String,
    pub select: String,
    pub line: String,
    pub text: String,
    pub muted: String,
    pub mark: String,
}

type Own = (&'static str, bool, [u32; 9]);

/// In the order of the fields of a look.
#[rustfmt::skip]
const LOOKS: [Own; 6] = [
    ("Graphite", true, [0x1a1d1f, 0x141618, 0x101213, 0x23272a, 0x2b3034, 0x2f3438, 0xeceae5, 0x9fa5a6, 0x63c2a0]),
    ("Harbor", true, [0x132230, 0x0c1824, 0x09131d, 0x1b2f41, 0x234058, 0x28455c, 0xeaf3f8, 0x9bb5c6, 0x6fd8ff]),
    ("Ember", true, [0x241a17, 0x1a1210, 0x130d0b, 0x33251f, 0x443028, 0x4a352c, 0xf7ebe2, 0xc0a598, 0xffb38a]),
    ("Plum", true, [0x211a2c, 0x171121, 0x100b18, 0x2e243d, 0x3d3051, 0x443659, 0xf2ecf9, 0xb0a2c4, 0xd2a8ff]),
    ("Paper", false, [0xfbfbf9, 0xeeefea, 0xffffff, 0xe7e9e5, 0xdde1dc, 0xd3d7d1, 0x1c2122, 0x525b5b, 0x0f7a57]),
    (PLAIN, true, [0x000000, 0x000000, 0x000000, 0x1f1f1f, 0x333333, 0x7a7a7a, 0xffffff, 0xd6d6d6, 0x4ff0b4]),
];

/// Chosen to see better, so nothing may soften it.
const PLAIN: &str = "High contrast";
const PLAIN_STATES: [u32; 4] = [0x4ff0b4, 0xffd24a, 0xff9580, 0x9cc8ff];

/// The looks the user made or was given.
static BROUGHT: Mutex<Vec<Look>> = Mutex::new(Vec::new());

fn own(&(name, dark, colours): &Own) -> Look {
    let [ground, side, sheet, hover, select, line, text, muted, mark] =
        colours.map(|c| format!("#{c:06x}"));
    Look {
        name: name.into(),
        dark,
        ground,
        side,
        sheet,
        hover,
        select,
        line,
        text,
        muted,
        mark,
    }
}

fn read_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6)?;
    u32::from_str_radix(digits, 16).ok()
}

/// How far apart two colours are to the eye, from 1 to 21, as the web guidelines measure it.
fn contrast(a: u32, b: u32) -> f32 {
    let light = |c: u32| {
        let part = |shift: u32, weight: f32| {
            let v = (c >> shift & 0xff) as f32 / 255.;
            weight
                * if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
        };
        part(16, 0.2126) + part(8, 0.7152) + part(0, 0.0722)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Look {
    /// What is wrong with it, for whoever wrote the file.
    fn check(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 24 {
            return Err("A look needs a name of up to 24 letters".into());
        }
        let colour = |what: &str, text: &str| {
            read_hex(text).ok_or(format!(
                "{what} has to be a colour like #1a1d1f, not \"{text}\""
            ))
        };
        let words = [("text", &self.text), ("muted", &self.muted)];
        let under = [
            ("ground", &self.ground),
            ("side", &self.side),
            ("sheet", &self.sheet),
            ("hover", &self.hover),
        ];
        for (what, text) in [
            ("select", &self.select),
            ("line", &self.line),
            ("mark", &self.mark),
        ] {
            colour(what, text)?;
        }
        for (word, text) in words {
            for (place, back) in under {
                let far = contrast(colour(word, text)?, colour(place, back)?);
                if far < 4.5 {
                    return Err(format!(
                        "\"{word}\" is hard to read on \"{place}\": {far:.1} to 1, and it needs 4.5"
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let look: Self = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        look.check()?;
        Ok(look)
    }
}

fn folder(data: &Path) -> PathBuf {
    data.join("looks")
}

/// Reads the looks of the user again. Returns what is wrong with the first bad one.
pub fn find_looks(data: &Path) -> Option<String> {
    let mut problem = None;
    let mut found: Vec<Look> = Vec::new();
    for file in std::fs::read_dir(folder(data))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = file.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        match Look::read(&path) {
            Ok(look) => {
                let taken = |name: &str| name.eq_ignore_ascii_case(look.name.trim());
                if !LOOKS.iter().any(|l| taken(l.0)) && !found.iter().any(|l| taken(&l.name)) {
                    found.push(look);
                }
            }
            Err(why) => {
                let name = file.file_name();
                problem.get_or_insert(format!("{}: {why}", name.to_string_lossy()));
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    if let Ok(mut brought) = BROUGHT.lock() {
        *brought = found;
    }
    problem
}

/// Writes a look among those of the user, and says where.
pub fn keep_look(data: &Path, look: &Look) -> Result<PathBuf, String> {
    let plain = |c: char| if c.is_alphanumeric() { c } else { '-' };
    let name: String = look.name.trim().to_lowercase().chars().map(plain).collect();
    let path = folder(data).join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(look).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(folder(data))
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// A copy of a look for the user to change.
pub fn copy_look(data: &Path, name: &str) -> Result<PathBuf, String> {
    let known = looks();
    let from = known.iter().find(|l| l.name == name).unwrap_or(&known[0]);
    let taken = |name: &String| known.iter().any(|l| l.name == *name);
    let mut names = (1..).map(|n| format!("My {name} {n}"));
    let name = names.find(|n| !taken(n)).unwrap_or_default();
    let look = Look {
        name,
        ..from.clone()
    };
    keep_look(data, &look)
}

/// The file of a look of the user.
pub fn look_file(data: &Path, name: &str) -> Option<PathBuf> {
    let files = std::fs::read_dir(folder(data)).ok()?;
    let mut paths = files.flatten().map(|f| f.path());
    paths.find(|path| Look::read(path).is_ok_and(|look| look.name.trim() == name))
}

pub fn is_built_in(name: &str) -> bool {
    LOOKS.iter().any(|l| l.0 == name)
}

/// Whether there is a picture behind the window. See `on_a_picture`.
static OVER_PICTURE: AtomicBool = AtomicBool::new(false);

/// Returns whether that is new.
pub fn over_picture(on: bool) -> bool {
    OVER_PICTURE.swap(on, Ordering::Relaxed) != on
}

impl Palette {
    /// What is told apart by a small step of tone is lost on a picture, so the steps are bigger.
    /// The side goes away from the page, which stays the lightest of a light look.
    fn on_a_picture(self) -> Self {
        let more = |c: Hsla, by: f32| c.blend(self.text.opacity(by));
        let light = !self.dark;
        let by = |in_light: f32, in_dark: f32| if light { in_light } else { in_dark };
        // On a darker side the marks have to be darker too.
        let mark = |c: Hsla| more(c, by(0.18, 0.));
        Self {
            muted: more(self.muted, 0.6),
            side: more(self.side, by(0.08, 0.)),
            hover: more(self.hover, 0.05),
            // The side takes the tone of the picture, so a tint over it always shows.
            select: match light {
                true => more(self.select, 0.12),
                false => self.text.opacity(0.17),
            },
            line: more(self.line, by(0.16, 0.1)),
            good: mark(self.good),
            warn: mark(self.warn),
            bad: mark(self.bad),
            info: mark(self.info),
            ..self
        }
    }
}

/// How opaque the side and the page have to be for the quiet words to read well over anything
/// that may be behind them: white behind a dark look, black behind a light one. The colours that
/// carry meaning always have an icon or a word too, so they need less. The page is for reading, so
/// it shows only a trace of the picture, and the side and the edges show more of it.
pub fn veils(p: &Palette) -> (f32, f32) {
    if p.name == PLAIN {
        return (1., 1.);
    }
    let behind = if p.dark { [1.; 3] } else { [0.; 3] };
    let parts = |c: Hsla| {
        let c = c.to_rgb();
        [c.r, c.g, c.b]
    };
    let over = |top: Hsla, under: [f32; 3], a: f32| {
        let top = parts(top);
        [0, 1, 2].map(|i| top[i] * a + under[i] * (1. - a))
    };
    let whole = |c: [f32; 3]| {
        let [r, g, b] = c.map(|c| (c * 255.).round() as u32);
        r << 16 | g << 8 | b
    };
    let words = [p.muted, p.good, p.warn, p.bad, p.info].map(|c| whole(parts(c)));
    let reads = |back: [f32; 3]| {
        let back = whole(back);
        contrast(words[0], back) >= 4.5 && words[1..].iter().all(|c| contrast(*c, back) >= 3.)
    };
    let enough = |from: u32, f: &dyn Fn(f32) -> bool| {
        let found = (from..100).map(|a| a as f32 / 100.).find(|a| f(*a));
        found.unwrap_or(1.)
    };
    let side = enough(68, &|a| reads(over(p.side, behind, a)));
    let under = over(p.side, behind, side);
    (side, enough(72, &|a| reads(over(p.ground, under, a))))
}

pub fn looks() -> Vec<Look> {
    let brought = BROUGHT.lock().map(|b| b.clone()).unwrap_or_default();
    LOOKS.iter().map(own).chain(brought).collect()
}

/// A palette is copied everywhere, so the few names there are stay for good.
fn kept(name: &str) -> &'static str {
    static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let Ok(mut names) = NAMES.lock() else {
        return LOOKS[0].0;
    };
    if let Some(known) = names.iter().find(|n| **n == name) {
        return known;
    }
    let name: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(name);
    name
}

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
    looks().into_iter().map(|l| kept(&l.name))
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

impl Palette {
    pub fn named(name: &str, colours: &str) -> Self {
        let known = looks();
        // Harbor took the place of Tide.
        let name = if name == "Tide" { "Harbor" } else { name };
        let look = known
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(name))
            .unwrap_or(&known[0]);
        Self::of(look, colours)
    }

    pub fn of(look: &Look, colours: &str) -> Self {
        let read = |text: &str| hex(read_hex(text).unwrap_or(0x808080));
        let set = COLOURS
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(colours))
            .unwrap_or(&COLOURS[0]);
        let states = match look.dark {
            _ if look.name == PLAIN => PLAIN_STATES,
            true => set.dark,
            false => set.light,
        };
        let [good, warn, bad, info] = states.map(hex);
        Self {
            name: kept(&look.name),
            dark: look.dark,
            ground: read(&look.ground),
            side: read(&look.side),
            sheet: read(&look.sheet),
            hover: read(&look.hover),
            select: read(&look.select),
            line: read(&look.line),
            text: read(&look.text),
            muted: read(&look.muted),
            good,
            warn,
            bad,
            info,
            mark: read(&look.mark),
        }
    }

    /// Nobody knows yet. It stands out without the colour of what waits for the user.
    pub fn doubt(&self) -> Hsla {
        self.text.blend(self.muted.opacity(0.3))
    }

    /// The mark of a verdict. Its words have no colour: see `words`.
    pub fn verdict(&self, v: Verdict) -> Hsla {
        match v {
            Verdict::Proven => self.good,
            Verdict::Outdated | Verdict::Unproven => self.doubt(),
            Verdict::Failed => self.bad,
        }
    }

    pub fn words(&self, v: Verdict) -> Hsla {
        match v {
            Verdict::Failed => self.text,
            _ => self.muted,
        }
    }

    /// Changing files is the one step that stands out in a strip.
    pub fn event(&self, k: EventKind) -> Hsla {
        match k {
            EventKind::Read | EventKind::Prompt => self.muted.opacity(0.22),
            EventKind::Run | EventKind::Done => self.muted.opacity(0.42),
            // Without colours, white or black is what stands out.
            EventKind::Edit if self.info == self.good => self.text,
            EventKind::Edit => self.info,
            EventKind::Waiting => self.warn,
            EventKind::Error => self.bad,
        }
    }
}

/// Makes `name` the theme of the window and of the library's own controls.
pub fn apply(name: &str, colours: &str, cx: &mut App) {
    let mut p = Palette::named(name, colours);
    if OVER_PICTURE.load(Ordering::Relaxed) && p.name != PLAIN {
        p = p.on_a_picture();
    }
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
    kit.font_size = px(16.);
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

#[cfg(test)]
mod tests {
    use super::*;
    // The framework has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn every_look_reads_well_and_a_bad_one_is_refused_with_its_reason() {
        for look in LOOKS.iter().map(own) {
            assert_eq!(look.check(), Ok(()), "{}", look.name);
        }
        for colour in BADGES {
            assert!(contrast(colour, ON_BADGE) >= 4.5, "{colour:06x}");
        }
        let pale = Look {
            muted: "#444444".into(),
            ..own(&LOOKS[0])
        };
        assert!(
            pale.check()
                .unwrap_err()
                .contains("\"muted\" is hard to read")
        );
        let wrong = Look {
            line: "red".into(),
            ..own(&LOOKS[0])
        };
        assert!(
            wrong
                .check()
                .unwrap_err()
                .contains("line has to be a colour")
        );
    }

    #[test]
    fn what_is_behind_the_window_never_hides_the_words() {
        for (name, ..) in LOOKS {
            for colours in colour_names() {
                let (side, page) = veils(&Palette::named(name, colours).on_a_picture());
                // Enough of it is seen to know what it is.
                let seen = side <= 0.85 && page <= 0.85;
                assert_eq!(seen, name != PLAIN, "{name}, {colours}: {side} {page}");
                // Most of the picture is at the side. The page is for reading.
                let left = (1. - side) * (1. - page);
                assert!(left <= 0.1 && left * 2. <= 1. - side, "{name}: {left}");
            }
        }
    }

    #[test]
    fn over_any_picture_the_chosen_row_and_the_edits_stand_out() {
        let whole = |c: Hsla| {
            let c = c.to_rgb();
            let [r, g, b] = [c.r, c.g, c.b].map(|c| (c * 255.).round() as u32);
            r << 16 | g << 8 | b
        };
        for (name, ..) in LOOKS.iter().filter(|l| l.0 != PLAIN) {
            for (colours, picture) in
                colour_names().flat_map(|c| [0x000000, 0xffffff].map(|behind| (c, hex(behind))))
            {
                let p = Palette::named(name, colours).on_a_picture();
                let (side, page) = veils(&p);
                let side = picture.blend(p.side.opacity(side));
                let page = side.blend(p.ground.opacity(page));
                let apart = |back: Hsla, a: Hsla, b: Hsla| {
                    contrast(whole(back.blend(a)), whole(back.blend(b)))
                };
                let row = apart(side, p.select, side);
                assert!(row >= 1.2, "{name}, {colours}: row {row}");
                let edit = apart(page, p.event(EventKind::Edit), p.event(EventKind::Run));
                assert!(edit >= 1.5, "{name}, {colours}: edit {edit}");
            }
        }
    }

    #[test]
    fn a_copied_look_comes_back_from_its_file() {
        let data = std::env::temp_dir().join(format!("alibi-looks-{}", alibi_core::new_id()));
        let path = copy_look(&data, "Ember").unwrap();
        assert_eq!(find_looks(&data), None);
        let copy = Palette::named("My Ember 1", "Clear");
        let ember = Palette::named("Ember", "Clear");
        assert!(copy.name == "My Ember 1" && copy.ground == ember.ground);
        std::fs::write(path, "{}").unwrap();
        assert!(find_looks(&data).is_some());
        std::fs::remove_dir_all(data).unwrap();
    }
}
